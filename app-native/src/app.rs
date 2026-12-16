//! Application shell: egui state and the per-frame update.

use eframe::egui;

use crate::{
    events::{AppEvent, EventSink},
    model::ThemeMode,
    service::AppService,
};

pub struct App {
    theme_mode: ThemeMode,
    events_rx: tokio::sync::mpsc::UnboundedReceiver<AppEvent>,
    last_event: Option<AppEvent>,
    service: Result<AppService, String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::theme::fonts::install_fonts(&cc.egui_ctx);
        crate::theme::apply(&cc.egui_ctx, ThemeMode::System);
        let (events, events_rx) = EventSink::new(cc.egui_ctx.clone());
        Self {
            theme_mode: ThemeMode::System,
            events_rx,
            last_event: None,
            service: AppService::new(events).map_err(|error| error.to_string()),
        }
    }

    pub fn theme_mode(&self) -> ThemeMode {
        self.theme_mode
    }

    pub fn set_theme_mode(&mut self, ctx: &egui::Context, mode: ThemeMode) {
        self.theme_mode = mode;
        crate::theme::apply(ctx, mode);
    }

    fn drain_events(&mut self) {
        while let Ok(event) = self.events_rx.try_recv() {
            self.last_event = Some(event);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events();
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(12.0);
            ui.heading("Cloud Folder Browser");
            match &self.service {
                Ok(_) => ui.label("Native egui shell — backend ready"),
                Err(error) => ui.colored_label(
                    crate::theme::LIGHT.danger,
                    format!("Backend could not start: {error}"),
                ),
            };
            ui.add_space(8.0);
            let mut mode = self.theme_mode;
            egui::ComboBox::from_label("Theme")
                .selected_text(match mode {
                    ThemeMode::System => "System",
                    ThemeMode::Light => "Light",
                    ThemeMode::Dark => "Dark",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut mode, ThemeMode::System, "System");
                    ui.selectable_value(&mut mode, ThemeMode::Light, "Light");
                    ui.selectable_value(&mut mode, ThemeMode::Dark, "Dark");
                });
            if mode != self.theme_mode {
                self.set_theme_mode(ctx, mode);
            }
        });
    }
}
