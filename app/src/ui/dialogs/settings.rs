//! `SyncSettingsForm` / the settings dialog.
//!
//! Ports `app/src/views/settings.ts`, the WinForms
//! `FormsSecondary/SyncSettingsForm*.cs` and `ProviderProxyRulesForm.cs`.
//! Three tabs (Downloads / DNS and proxy / Advanced) hold the ModernUi cards,
//! a route bar picks the default download route, and the footer exports or
//! imports an encrypted settings backup next to the primary action.

use eframe::egui::{self, Align, Color32, Layout, RichText, TextEdit};

use crate::{
    app::App,
    model::{
        BackupPreview, FlareSolverrTestResult, NetworkDiagnosticsView, ProviderHealthResultView,
        ProviderProxyRuleInput, ProviderProxyRuleView, ProviderRouteOption, RouteOption, Settings,
        Snapshot,
    },
    theme::Palette,
    ui::dialogs::Dialog,
};

const LABEL_WIDTH: f32 = 136.0;
const FIELD_HEIGHT: f32 = 22.0;

const OVERWRITE_LABELS: [&str; 4] = ["None", "Overwrite all", "Overwrite older", "Ask"];
const DNS_PROVIDER_LABELS: [&str; 6] = [
    "System (Windows)",
    "Cloudflare (1.1.1.1)",
    "Google (8.8.8.8)",
    "Quad9 (9.9.9.9)",
    "AdGuard (94.140.14.14)",
    "Custom",
];
const DNS_TRANSPORT_LABELS: [&str; 3] = ["DNS (UDP)", "DNS-over-HTTPS", "DNS-over-TLS"];
const PROXY_MODE_LABELS: [&str; 3] = ["Direct (no proxy)", "System proxy", "Custom proxy"];
const RULE_MODE_LABELS: [&str; 3] = ["Direct", "System", "Custom"];

const INVALID_PROXY_URL_MESSAGE: &str = "Invalid proxy rule: Proxy must be an HTTP(S) or SOCKS server URL without credentials or a path, for example http://127.0.0.1:8080 or socks5://127.0.0.1:1080.";

// ---------------------------------------------------------------------------
// Pure state helpers (unit tested below)
// ---------------------------------------------------------------------------

fn label_at(labels: &[&'static str], index: u8) -> &'static str {
    labels.get(usize::from(index)).copied().unwrap_or("")
}

fn rule_mode_label(index: u8) -> &'static str {
    label_at(&RULE_MODE_LABELS, index)
}

/// Mirrors the backend's `validate_settings` so the dialog can show the same
/// message before a round trip; the backend still validates on save.
fn validate_draft(settings: &Settings) -> Option<String> {
    if !(1..=32).contains(&settings.maximum_downloads) {
        return Some("Concurrent downloads must be between 1 and 32.".into());
    }
    if !(1..=8).contains(&settings.maximum_segments_per_file) {
        return Some("Segments per large file must be between 1 and 8.".into());
    }
    if !(1..=32).contains(&settings.maximum_downloads_per_host) {
        return Some("Downloads per host must be between 1 and 32.".into());
    }
    if settings.overwrite_mode > 3 || settings.dns_provider > 5 || settings.dns_transport > 2 {
        return Some("A selected network/download mode is unknown.".into());
    }
    if settings.dns_provider == 5 && settings.custom_dns_server.trim().is_empty() {
        return Some("Enter a custom DNS endpoint.".into());
    }
    if settings.proxy_mode > 2 {
        return Some("Unknown proxy mode.".into());
    }
    if !(5..=120).contains(&settings.connect_timeout_seconds) {
        return Some("The connect timeout must be between 5 and 120 seconds.".into());
    }
    if !(0.0..=1.0).contains(&settings.check_file_size_error) {
        return Some("The accepted size ratio must be between 0 and 1.".into());
    }
    None
}

/// `BackupPasswordForm` validation: at least 8 characters and, for export,
/// the confirmation must match.
fn backup_password_problem(password: &str, confirmation: Option<&str>) -> Option<String> {
    // The C# TextBox counts UTF-16 code units, not Unicode scalars.
    if password.encode_utf16().count() < 8 {
        return Some("Password too short: Use at least 8 characters.".into());
    }
    if let Some(confirmation) = confirmation
        && password != confirmation
    {
        return Some("Check password: The passwords do not match.".into());
    }
    None
}

fn backup_file_name(stamp: &str) -> String {
    format!("CloudFolderBrowser-backup-{stamp}.cfbackup")
}

fn backup_import_message(account_count: usize) -> String {
    format!(
        "Ready to import this backup. This will replace current settings, saved shares, and provider proxy rules, then merge {account_count} account(s) (matching IDs are updated)."
    )
}

fn network_ready_text(view: &NetworkDiagnosticsView) -> String {
    format!(
        "Ready — DNS {} ms; HTTPS {} in {} ms",
        view.dns_latency_ms, view.status_code, view.http_latency_ms
    )
}

fn health_state_tone(state: &str) -> StatusTone {
    match state {
        "Online" => StatusTone::Success,
        "Degraded" => StatusTone::Accent,
        _ => StatusTone::Danger,
    }
}

fn provider_health_status(results: &[ProviderHealthResultView]) -> StatusLine {
    let mut online = 0_usize;
    let mut degraded = 0_usize;
    let mut unreachable = 0_usize;
    for result in results {
        match result.state.as_str() {
            "Online" => online += 1,
            "Degraded" => degraded += 1,
            _ => unreachable += 1,
        }
    }
    let tone = if unreachable > 0 {
        StatusTone::Danger
    } else if degraded > 0 {
        StatusTone::Muted
    } else {
        StatusTone::Success
    };
    StatusLine {
        text: format!("{online} online • {degraded} degraded • {unreachable} unreachable"),
        tone,
    }
}

fn selected_route_name(routes: &[RouteOption], id: &str) -> String {
    routes
        .iter()
        .find(|route| route.id == id)
        .or_else(|| routes.first())
        .map(|route| route.name.clone())
        .unwrap_or_else(|| "Automatic".into())
}

/// A preferred route whose account was removed must not be saved back: the
/// C# combo falls back to index 0 and saves that.
fn normalize_preferred_route(id: &mut String, routes: &[RouteOption]) {
    if !routes.iter().any(|route| route.id == *id) {
        *id = cfb_net::route_ids::AUTOMATIC.to_owned();
    }
}

fn custom_dns_enabled(provider: u8) -> bool {
    provider == 5
}

fn dns_transport_enabled(provider: u8) -> bool {
    provider != 0
}

fn proxy_details_enabled(mode: u8) -> bool {
    mode == 2
}

fn dns_endpoint_hint(transport: u8) -> &'static str {
    match transport {
        1 => "https://dns.example/dns-query",
        2 => "dns.example:853",
        _ => "IP address or IP:port",
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Downloads,
    Network,
    Advanced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsView {
    Main,
    ProxyRules,
    ProviderHealth,
    Diagnostics,
    BackupExport,
    BackupImport,
    ImportConfirm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum StatusTone {
    #[default]
    Muted,
    Success,
    Danger,
    Accent,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct StatusLine {
    text: String,
    tone: StatusTone,
}

impl StatusLine {
    fn muted(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: StatusTone::Muted,
        }
    }

    fn success(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: StatusTone::Success,
        }
    }

    fn danger(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: StatusTone::Danger,
        }
    }

    fn color(&self, p: &Palette) -> Color32 {
        match self.tone {
            StatusTone::Muted => p.muted,
            StatusTone::Success => p.success,
            StatusTone::Danger => p.danger,
            StatusTone::Accent => p.accent,
        }
    }
}

/// One rule in the `ProviderProxyRulesForm` list plus its pending password
/// edit. `password: None` keeps the stored password.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProxyRuleDraft {
    route_key: String,
    route_name: String,
    mode: u8,
    proxy_url: String,
    username: String,
    has_password: bool,
    bypass_local: bool,
    password: Option<String>,
}

impl ProxyRuleDraft {
    fn from_view(rule: &ProviderProxyRuleView) -> Self {
        Self {
            route_key: rule.route_key.clone(),
            route_name: rule.route_name.clone(),
            mode: rule.mode,
            proxy_url: rule.proxy_url.clone(),
            username: rule.username.clone(),
            has_password: rule.has_password,
            bypass_local: rule.bypass_local,
            password: None,
        }
    }

    fn to_input(&self) -> ProviderProxyRuleInput {
        ProviderProxyRuleInput {
            route_key: self.route_key.clone(),
            mode: self.mode,
            proxy_url: self.proxy_url.clone(),
            username: self.username.clone(),
            password: self.password.clone(),
            bypass_local: self.bypass_local,
        }
    }

    /// The four ListView cells: Provider / Mode / Proxy / Auth.
    fn table_cells(&self) -> [String; 4] {
        [
            self.route_name.clone(),
            rule_mode_label(self.mode).to_owned(),
            if self.mode == 2 {
                self.proxy_url.clone()
            } else {
                "—".into()
            },
            if self.username.trim().is_empty() {
                "No".into()
            } else {
                "Yes".into()
            },
        ]
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ProxyRuleEditorState {
    existing_key: Option<String>,
    route_key: String,
    mode: u8,
    proxy_url: String,
    username: String,
    password: String,
    has_password: bool,
    bypass_local: bool,
    error: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct ProxyRulesState {
    drafts: Vec<ProxyRuleDraft>,
    options: Vec<ProviderRouteOption>,
    selected: Option<String>,
    loaded: bool,
    error: Option<String>,
    editor: Option<ProxyRuleEditorState>,
}

#[derive(Debug, Clone, Default)]
struct HealthState {
    results: Vec<ProviderHealthResultView>,
    status: StatusLine,
}

#[derive(Debug, Clone, Default)]
struct BackupState {
    password: String,
    confirm: String,
    error: Option<String>,
    data: Option<Vec<u8>>,
    preview: Option<BackupPreview>,
    /// Where the encrypted export is written once the background work ends.
    export_path: Option<std::path::PathBuf>,
}

pub struct SettingsState {
    pub draft: Settings,
    pub error: Option<String>,
    tab: SettingsTab,
    view: SettingsView,
    busy: bool,
    /// A backup operation is in flight; kept apart from the network flags so
    /// one completion cannot clear the other's busy state.
    backup_busy: bool,
    network_request: u64,
    health_request: u64,
    flare_request: u64,
    network_status: StatusLine,
    flare_status: StatusLine,
    diagnostics: Option<Box<NetworkDiagnosticsView>>,
    diagnostics_copied: bool,
    health: Option<Box<HealthState>>,
    proxy_rules: Option<Box<ProxyRulesState>>,
    backup: Option<Box<BackupState>>,
    /// Latest background backup operation; older results are dropped.
    pub(crate) backup_request: u64,
    /// Set by "Manage accounts"; the host opens the Accounts dialog on top.
    pending_accounts: bool,
}

impl SettingsState {
    /// Test-only helper so the layout audit can open sub-views that would
    /// otherwise need network results or a real backend.
    #[cfg(test)]
    pub(crate) fn audit_view(app: &mut App, view: &str) -> Option<Self> {
        let mut state = Self::new(app);
        match view {
            "proxy-rules" => open_proxy_rules(app, &mut state),
            "provider-health" => {
                state.health = Some(Box::new(HealthState::default()));
                state.view = SettingsView::ProviderHealth;
            }
            _ => return None,
        }
        Some(state)
    }

    pub fn new(app: &App) -> Self {
        let draft = app
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.settings.clone())
            .unwrap_or_default();
        Self::from_settings(draft)
    }

    /// Test-only: fill the open sub-view with a thousand rows so the layout
    /// audit can prove it scales.
    #[cfg(test)]
    pub(crate) fn stress_fill(&mut self) {
        if let Some(rules) = self.proxy_rules.as_mut() {
            rules.drafts = (0..1000)
                .map(|index| ProxyRuleDraft {
                    route_key: format!("route-{index:04}"),
                    route_name: format!("Provider {index:04}"),
                    mode: if index % 3 == 0 { 0 } else { 2 },
                    proxy_url: format!("http://proxy-{index:04}.example.net:8080"),
                    username: if index % 2 == 0 {
                        "user".into()
                    } else {
                        String::new()
                    },
                    has_password: index % 2 == 0,
                    bypass_local: index % 2 == 0,
                    password: None,
                })
                .collect();
            rules.selected = Some("route-0000".into());
        }
    }

    fn from_settings(draft: Settings) -> Self {
        Self {
            draft,
            error: None,
            tab: SettingsTab::Downloads,
            view: SettingsView::Main,
            busy: false,
            backup_busy: false,
            network_request: 0,
            health_request: 0,
            flare_request: 0,
            network_status: StatusLine::muted("Test DNS and HTTPS with these settings."),
            flare_status: StatusLine::muted("Direct mode is active"),
            diagnostics: None,
            diagnostics_copied: false,
            health: None,
            proxy_rules: None,
            backup: None,
            backup_request: 0,
            pending_accounts: false,
        }
    }

    /// Result of the background backup export: writes the bytes and returns
    /// a toast message on success.
    pub(crate) fn backup_exported(&mut self, result: Result<Vec<u8>, String>) -> Option<String> {
        self.backup_busy = false;
        self.sync_busy();
        match result {
            Ok(bytes) => {
                let path = self
                    .backup
                    .as_ref()
                    .and_then(|backup| backup.export_path.clone());
                match path.map(|path| std::fs::write(&path, bytes)) {
                    Some(Err(error)) => {
                        set_backup_error(self, format!("Could not write the backup: {error}"));
                        None
                    }
                    Some(Ok(())) => {
                        self.backup = None;
                        self.view = SettingsView::Main;
                        Some("Encrypted backup exported successfully.".into())
                    }
                    // No destination means the dialog was dismissed meanwhile.
                    None => None,
                }
            }
            Err(error) => {
                set_backup_error(self, error);
                None
            }
        }
    }

    /// Result of the background backup password check.
    pub(crate) fn backup_previewed(&mut self, result: Result<BackupPreview, String>) {
        self.backup_busy = false;
        self.sync_busy();
        match result {
            Ok(preview) => {
                if let Some(backup) = &mut self.backup {
                    backup.preview = Some(preview);
                    backup.error = None;
                    self.view = SettingsView::ImportConfirm;
                }
            }
            Err(error) => set_backup_error(self, error),
        }
    }

    /// Result of the background backup import; returns the new snapshot.
    pub(crate) fn backup_imported(
        &mut self,
        result: Result<Box<Snapshot>, String>,
    ) -> Option<Box<Snapshot>> {
        self.backup_busy = false;
        self.sync_busy();
        match result {
            Ok(snapshot) => {
                self.backup = None;
                self.view = SettingsView::Main;
                self.error = None;
                Some(snapshot)
            }
            Err(error) => {
                set_backup_error(self, error);
                None
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

pub fn show(
    ctx: &egui::Context,
    app: &mut App,
    state: &mut SettingsState,
    opened: &mut Vec<Dialog>,
) -> bool {
    let _ = opened;
    let p = app.palette();
    let mut keep = true;
    let width = (ctx.available_rect().width() - 80.0).clamp(520.0, 1040.0);
    let max_height = (ctx.available_rect().height() - 280.0).max(200.0);
    let routes: Vec<RouteOption> = app
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.routes.clone())
        .unwrap_or_default();
    let modal = egui::Modal::new(egui::Id::new("settings-dialog")).show(ctx, |ui| {
        ui.set_width(width);
        match state.view {
            SettingsView::Main => settings_main(ui, &p, app, state, &routes, max_height, &mut keep),
            SettingsView::ProxyRules => proxy_rules_view(ui, &p, app, state),
            SettingsView::ProviderHealth => provider_health_view(ui, &p, app, state),
            SettingsView::Diagnostics => diagnostics_view(ui, &p, state),
            SettingsView::BackupExport => backup_password_view(ui, &p, app, state, true),
            SettingsView::BackupImport => backup_password_view(ui, &p, app, state, false),
            SettingsView::ImportConfirm => import_confirm_view(ui, &p, app, state),
        }
    });
    // A backdrop click must not throw away edited settings; Escape, X and
    // Cancel close the dialog.
    let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    if modal.should_close() && escape && !state.busy {
        let editor_open = state.view == SettingsView::ProxyRules
            && state
                .proxy_rules
                .as_ref()
                .is_some_and(|rules| rules.editor.is_some());
        if editor_open {
            // Escape closes the inline rule editor, not the whole page.
            if let Some(rules) = state.proxy_rules.as_mut() {
                rules.editor = None;
            }
        } else {
            match state.view {
                SettingsView::Main => keep = false,
                _ => state.view = SettingsView::Main,
            }
        }
    }
    if state.pending_accounts {
        state.pending_accounts = false;
        opened.push(Dialog::Accounts(
            crate::ui::dialogs::accounts::AccountsState::new(app),
        ));
    }
    keep
}

// ---------------------------------------------------------------------------
// Main settings page
// ---------------------------------------------------------------------------

fn settings_main(
    ui: &mut egui::Ui,
    p: &Palette,
    app: &mut App,
    state: &mut SettingsState,
    routes: &[RouteOption],
    max_height: f32,
    keep: &mut bool,
) {
    ui.add_space(4.0);
    if crate::ui::dialogs::dialog_header(ui, "Download and network settings", p, !state.busy) {
        *keep = false;
    }
    ui.add_space(4.0);
    route_bar(ui, p, state, routes);
    ui.add_space(6.0);
    tab_strip(ui, p, &mut state.tab);
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .id_salt("settings-main")
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| match state.tab {
            SettingsTab::Downloads => downloads_tab(ui, p, app, state),
            SettingsTab::Network => network_tab(ui, p, app, state),
            SettingsTab::Advanced => advanced_tab(ui, p, state),
        });
    if let Some(error) = &state.error {
        ui.add_space(4.0);
        ui.colored_label(p.danger, error);
    }
    ui.add_space(6.0);
    settings_footer(ui, p, app, state, keep);
}

fn route_bar(ui: &mut egui::Ui, p: &Palette, state: &mut SettingsState, routes: &[RouteOption]) {
    normalize_preferred_route(&mut state.draft.preferred_debrid_route_id, routes);
    egui::Frame::new()
        .fill(p.surface)
        .stroke(egui::Stroke::new(1.0_f32, p.frame_border))
        .inner_margin(egui::Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Default download route")
                        .strong()
                        .color(p.text),
                );
                let selected = selected_route_name(routes, &state.draft.preferred_debrid_route_id);
                egui::ComboBox::from_id_salt("settings-route")
                    .width(260.0)
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for route in routes {
                            ui.selectable_value(
                                &mut state.draft.preferred_debrid_route_id,
                                route.id.clone(),
                                &route.name,
                            );
                        }
                    });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(crate::ui::primary_button("Manage accounts", p))
                        .clicked()
                    {
                        state.pending_accounts = true;
                    }
                });
            });
        });
}

fn tab_strip(ui: &mut egui::Ui, p: &Palette, tab: &mut SettingsTab) {
    ui.horizontal(|ui| {
        for (value, label) in [
            (SettingsTab::Downloads, "Downloads"),
            (SettingsTab::Network, "DNS and proxy"),
            (SettingsTab::Advanced, "Advanced"),
        ] {
            let selected = *tab == value;
            let button = if selected {
                crate::ui::primary_button(label, p)
            } else {
                crate::ui::subtle_button(label, p)
            };
            if ui.add(button).clicked() {
                *tab = value;
            }
        }
    });
}

fn settings_footer(
    ui: &mut egui::Ui,
    p: &Palette,
    app: &mut App,
    state: &mut SettingsState,
    keep: &mut bool,
) {
    ui.horizontal(|ui| {
        if ui
            .add(crate::ui::subtle_button("Export backup", p))
            .clicked()
        {
            start_export(app, state);
        }
        if ui
            .add(crate::ui::subtle_button("Import backup", p))
            .clicked()
        {
            start_import(app, state);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let busy = state.busy;
            if ui
                .add_enabled(!busy, crate::ui::primary_button("Done", p))
                .clicked()
                && save_settings(app, state)
            {
                *keep = false;
            }
            if ui
                .add_enabled(!busy, crate::ui::subtle_button("Cancel", p))
                .clicked()
            {
                *keep = false;
            }
        });
    });
}

// ---------------------------------------------------------------------------
// Downloads tab
// ---------------------------------------------------------------------------

fn downloads_tab(ui: &mut egui::Ui, p: &Palette, app: &mut App, state: &mut SettingsState) {
    card_grid(ui, |left, right| {
        card(
            left,
            p,
            "Download behavior",
            "How files are written to disk",
            |ui| {
                field(ui, p, "Concurrent downloads", |ui| {
                    ui.add(egui::DragValue::new(&mut state.draft.maximum_downloads).range(1..=32));
                });
                field(ui, p, "Segments per large file", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut state.draft.maximum_segments_per_file)
                            .range(1..=8),
                    );
                });
                field(ui, p, "Existing file", |ui| {
                    combo_u8(
                        ui,
                        "overwrite-mode",
                        &mut state.draft.overwrite_mode,
                        &OVERWRITE_LABELS,
                        170.0,
                    );
                });
                ui.checkbox(
                    &mut state.draft.folder_new_files,
                    "Use a dated “New Files” folder",
                );
                field(ui, p, "Speed limit (KiB/s)", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut state.draft.bandwidth_limit_kib_per_second)
                            .range(0..=1_000_000)
                            .speed(10.0),
                    );
                });
            },
        );
        card(
            right,
            p,
            "File verification",
            "Detect incomplete or mismatched files",
            |ui| {
                ui.checkbox(
                    &mut state.draft.check_downloaded_file_size,
                    "Verify downloaded file size",
                );
                ui.checkbox(
                    &mut state.draft.remote_checksum_validation_enabled,
                    "Validate remote checksums when provided",
                );
                ui.checkbox(
                    &mut state.draft.verify_sha256,
                    "Store and verify SHA-256 integrity manifest",
                );
                field(ui, p, "Accepted size ratio", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut state.draft.check_file_size_error)
                            .range(0.0..=1.0)
                            .speed(0.01)
                            .max_decimals(4),
                    );
                });
            },
        );
    });
    ui.add_space(8.0);
    card_grid(ui, |left, right| {
        card(
            left,
            p,
            "Recovery policy",
            "Retries used for interrupted transfers",
            |ui| {
                field(ui, p, "Maximum retries", |ui| {
                    ui.add(egui::DragValue::new(&mut state.draft.retry_max).range(0..=100));
                });
                field(ui, p, "Base delay (ms)", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut state.draft.retry_delay)
                            .range(0..=600_000)
                            .speed(50.0),
                    );
                });
                note(
                    ui,
                    p,
                    "Retries use exponential backoff. Partial .part files remain available for HTTP Range resume.",
                );
            },
        );
        card(
            right,
            p,
            "Cloudflare access",
            "FlareSolverr or TRAWL via the /v1 API",
            |ui| {
                ui.checkbox(
                    &mut state.draft.flare_solverr_enabled,
                    "Use a browser session when challenged",
                );
                let enabled = state.draft.flare_solverr_enabled;
                field(ui, p, "Server URL", |ui| {
                    let _ = ui.add_enabled(
                        enabled,
                        TextEdit::singleline(&mut state.draft.flare_solverr_url)
                            .hint_text(cfb_net::DEFAULT_FLARE_SOLVERR_URL),
                    );
                });
                field(ui, p, "Timeout (seconds)", |ui| {
                    ui.add_enabled(
                        enabled,
                        egui::DragValue::new(&mut state.draft.flare_solverr_timeout_seconds)
                            .range(5..=600),
                    );
                });
                if ui
                    .add_enabled(enabled, crate::ui::subtle_button("Test connection", p))
                    .clicked()
                {
                    test_flare(app, state);
                }
                status_line(ui, p, &state.flare_status);
            },
        );
    });
}

// ---------------------------------------------------------------------------
// DNS and proxy tab
// ---------------------------------------------------------------------------

fn network_tab(ui: &mut egui::Ui, p: &Palette, app: &mut App, state: &mut SettingsState) {
    card_grid(ui, |left, right| {
        card(
            left,
            p,
            "DNS resolver",
            "Choose a preset or enter your own DNS server",
            |ui| {
                field(ui, p, "Resolver", |ui| {
                    combo_u8(
                        ui,
                        "dns-provider",
                        &mut state.draft.dns_provider,
                        &DNS_PROVIDER_LABELS,
                        230.0,
                    );
                });
                field(ui, p, "Protocol", |ui| {
                    let enabled = dns_transport_enabled(state.draft.dns_provider);
                    ui.add_enabled_ui(enabled, |ui| {
                        combo_u8(
                            ui,
                            "dns-transport",
                            &mut state.draft.dns_transport,
                            &DNS_TRANSPORT_LABELS,
                            230.0,
                        );
                    });
                });
                field(ui, p, "Custom endpoint", |ui| {
                    let enabled = custom_dns_enabled(state.draft.dns_provider);
                    let hint = dns_endpoint_hint(state.draft.dns_transport);
                    let _ = ui.add_enabled(
                        enabled,
                        TextEdit::singleline(&mut state.draft.custom_dns_server).hint_text(hint),
                    );
                });
                ui.checkbox(
                    &mut state.draft.dns_fallback_to_system,
                    "Fall back to Windows DNS if unavailable",
                );
                ui.checkbox(&mut state.draft.prefer_ipv6, "Prefer IPv6 addresses");
                note(
                    ui,
                    p,
                    "Encrypted DNS uses verified TLS. Results are cached using the server-provided TTL.",
                );
            },
        );
        card(
            right,
            p,
            "Proxy",
            "Direct, Windows system proxy, HTTP(S), or SOCKS",
            |ui| {
                field(ui, p, "Mode", |ui| {
                    combo_u8(
                        ui,
                        "proxy-mode",
                        &mut state.draft.proxy_mode,
                        &PROXY_MODE_LABELS,
                        230.0,
                    );
                });
                let custom = proxy_details_enabled(state.draft.proxy_mode);
                field(ui, p, "Proxy URL", |ui| {
                    let _ = ui.add_enabled(
                        custom,
                        TextEdit::singleline(&mut state.draft.proxy_url)
                            .hint_text("http://host:port or socks5://host:port"),
                    );
                });
                field(ui, p, "Username", |ui| {
                    let _ = ui.add_enabled(
                        custom,
                        TextEdit::singleline(&mut state.draft.proxy_username),
                    );
                });
                field(ui, p, "Password", |ui| {
                    let _ = ui.add_enabled(
                        custom,
                        TextEdit::singleline(&mut state.draft.proxy_password).password(true),
                    );
                });
                field(ui, p, "Connect timeout", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut state.draft.connect_timeout_seconds)
                            .range(5..=120),
                    );
                });
                ui.add_enabled(
                    custom,
                    egui::Checkbox::new(
                        &mut state.draft.proxy_bypass_local,
                        "Bypass proxy for local addresses",
                    ),
                );
                note(ui, p, "Passwords are encrypted for this Windows user.");
                if ui
                    .add(crate::ui::subtle_button("Proxy rules...", p))
                    .clicked()
                {
                    open_proxy_rules(app, state);
                }
            },
        );
    });
    ui.add_space(8.0);
    diagnostics_bar(ui, p, app, state);
}

fn diagnostics_bar(ui: &mut egui::Ui, p: &Palette, app: &mut App, state: &mut SettingsState) {
    egui::Frame::new()
        .fill(p.surface)
        .stroke(egui::Stroke::new(1.0_f32, p.frame_border))
        .inner_margin(egui::Margin::symmetric(12, 7))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let busy = state.busy;
                    if ui
                        .add_enabled(!busy, crate::ui::primary_button("Run test", p))
                        .clicked()
                    {
                        run_diagnostics(app, state);
                    }
                    if ui
                        .add_enabled(!busy, crate::ui::subtle_button("Providers", p))
                        .clicked()
                    {
                        open_provider_health(app, state);
                    }
                    if ui.add(crate::ui::subtle_button("Clear cache", p)).clicked() {
                        clear_cache(app, state);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&state.network_status.text)
                                    .color(state.network_status.color(p)),
                            )
                            .truncate(),
                        );
                    });
                });
            });
        });
}

// ---------------------------------------------------------------------------
// Advanced tab
// ---------------------------------------------------------------------------

fn advanced_tab(ui: &mut egui::Ui, p: &Palette, state: &mut SettingsState) {
    card_grid(ui, |left, right| {
        card(
            left,
            p,
            "Transfer engine",
            "Download concurrency and automatic reliability",
            |ui| {
                ui.checkbox(
                    &mut state.draft.segmented_downloads_enabled,
                    "Enable segmented downloads",
                );
                field(ui, p, "Downloads per host", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut state.draft.maximum_downloads_per_host)
                            .range(1..=32),
                    );
                });
                note(
                    ui,
                    p,
                    "Resume data, checksum validation, route scoring, adaptive workers, and fair scheduling are applied automatically.",
                );
            },
        );
        card(
            right,
            p,
            "Post-processing",
            "Optional extraction and recovery tools",
            |ui| {
                ui.checkbox(
                    &mut state.draft.archive_post_processing_enabled,
                    "Extract completed archives",
                );
                ui.checkbox(
                    &mut state.draft.par2_repair_enabled,
                    "Run PAR2 repair before extraction",
                );
                field(ui, p, "7-Zip executable", |ui| {
                    let _ = ui.add(
                        TextEdit::singleline(&mut state.draft.archive_tool_path)
                            .hint_text("Optional; ZIP has a built-in fallback"),
                    );
                });
                field(ui, p, "PAR2 executable", |ui| {
                    let _ = ui.add(
                        TextEdit::singleline(&mut state.draft.par2_tool_path)
                            .hint_text("par2.exe or par2cmdline.exe"),
                    );
                });
                field(ui, p, "Archive password", |ui| {
                    let _ = ui.add(
                        TextEdit::singleline(&mut state.draft.archive_password).password(true),
                    );
                });
                note(
                    ui,
                    p,
                    "Passwords are protected for this Windows user. RAR and 7z require 7-Zip; PAR2 requires an external executable.",
                );
            },
        );
    });
}

// ---------------------------------------------------------------------------
// Save, diagnostics and FlareSolverr actions
// ---------------------------------------------------------------------------

fn save_settings(app: &mut App, state: &mut SettingsState) -> bool {
    if let Some(problem) = validate_draft(&state.draft) {
        state.error = Some(problem);
        return false;
    }
    let result = match &app.service {
        Ok(service) => service
            .save_settings(state.draft.clone())
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.clone()),
    };
    match result {
        Ok(saved) => {
            if let Some(snapshot) = &mut app.snapshot {
                snapshot.settings = saved.clone();
            }
            state.draft = saved;
            state.error = None;
            true
        }
        Err(error) => {
            state.error = Some(error);
            false
        }
    }
}

fn run_diagnostics(app: &mut App, state: &mut SettingsState) {
    state.network_status = StatusLine::muted("Resolving example.com and testing HTTPS...");
    let settings = state.draft.clone();
    match &app.service {
        Ok(service) => {
            state.network_request = service.spawn_network_diagnostics(settings);
            state.sync_busy();
        }
        Err(error) => {
            state.network_status = StatusLine::danger(format!("Failed: {error}"));
        }
    }
}

fn clear_cache(app: &mut App, state: &mut SettingsState) {
    let result = match &app.service {
        Ok(service) => service.clear_dns_cache().map_err(|error| error.to_string()),
        Err(error) => Err(error.clone()),
    };
    state.network_status = match result {
        Ok(()) => StatusLine::success("DNS cache cleared"),
        Err(error) => StatusLine::danger(format!("Failed: {error}")),
    };
}

fn open_provider_health(app: &mut App, state: &mut SettingsState) {
    if !save_settings(app, state) {
        if let Some(error) = state.error.clone() {
            let message = error
                .strip_prefix("invalid input: ")
                .unwrap_or(error.as_str());
            app.toast(format!("Invalid network settings: {message}"), true);
        }
        return;
    }
    state.health = Some(Box::new(HealthState::default()));
    state.view = SettingsView::ProviderHealth;
    run_health_check(app, state);
}

fn run_health_check(app: &mut App, state: &mut SettingsState) {
    if let Some(health) = &mut state.health {
        health.status = StatusLine::muted("Checking providers...");
    }
    match &app.service {
        Ok(service) => {
            state.health_request = service.spawn_provider_health();
            state.sync_busy();
        }
        Err(error) => {
            if let Some(health) = &mut state.health {
                health.status = StatusLine::danger(format!("Failed: {error}"));
            }
        }
    }
}

impl SettingsState {
    /// Whether `request_id` belongs to one of this dialog's background jobs.
    pub(crate) fn matches_request(&self, request_id: u64) -> bool {
        request_id != 0
            && (self.network_request == request_id
                || self.health_request == request_id
                || self.flare_request == request_id
                || self.backup_request == request_id)
    }

    fn sync_busy(&mut self) {
        self.busy = self.backup_busy
            || self.network_request != 0
            || self.health_request != 0
            || self.flare_request != 0;
    }

    pub(crate) fn apply_network_diagnostics(
        &mut self,
        request_id: u64,
        result: Result<NetworkDiagnosticsView, String>,
    ) {
        if request_id != self.network_request {
            return;
        }
        self.network_request = 0;
        self.sync_busy();
        match result {
            Ok(view) => {
                self.network_status = StatusLine::success(network_ready_text(&view));
                self.diagnostics = Some(Box::new(view));
                self.diagnostics_copied = false;
                if self.view == SettingsView::Main {
                    self.view = SettingsView::Diagnostics;
                }
            }
            Err(error) => self.network_status = StatusLine::danger(format!("Failed: {error}")),
        }
    }

    pub(crate) fn apply_provider_health(
        &mut self,
        request_id: u64,
        result: Result<Vec<ProviderHealthResultView>, String>,
    ) {
        if request_id != self.health_request {
            return;
        }
        self.health_request = 0;
        self.sync_busy();
        if let Some(health) = &mut self.health {
            match result {
                Ok(results) => {
                    health.status = provider_health_status(&results);
                    health.results = results;
                }
                Err(error) => {
                    health.results.clear();
                    health.status = StatusLine::danger(format!("Failed: {error}"));
                }
            }
        }
    }

    pub(crate) fn apply_flare_result(
        &mut self,
        request_id: u64,
        result: Result<FlareSolverrTestResult, String>,
    ) {
        if request_id != self.flare_request {
            return;
        }
        self.flare_request = 0;
        self.sync_busy();
        self.flare_status = match result {
            Ok(result) if result.ok => StatusLine::success(result.message),
            Ok(result) => StatusLine::danger(format!("Failed: {}", result.message)),
            Err(error) => StatusLine::danger(format!("Failed: {error}")),
        };
    }
}

fn test_flare(app: &mut App, state: &mut SettingsState) {
    state.flare_status = StatusLine::muted("Testing...");
    let url = state.draft.flare_solverr_endpoint().to_owned();
    let timeout = state.draft.flare_solverr_timeout_seconds;
    match &app.service {
        Ok(service) => {
            state.flare_request = service.spawn_flare_solverr(url, timeout);
            state.sync_busy();
        }
        Err(error) => {
            state.flare_status = StatusLine::danger(format!("Failed: {error}"));
        }
    }
}

// ---------------------------------------------------------------------------
// Provider health
// ---------------------------------------------------------------------------

fn provider_health_view(ui: &mut egui::Ui, p: &Palette, app: &mut App, state: &mut SettingsState) {
    ui.label(
        RichText::new("Provider health")
            .size(15.0)
            .strong()
            .color(p.text),
    );
    ui.label(
        RichText::new(
            "Checks endpoint reachability through each provider DNS/proxy route. Credentials are not sent.",
        )
        .color(p.muted),
    );
    ui.add_space(6.0);
    let (mut retest, mut close) = (false, false);
    if let Some(health) = &state.health {
        let available = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt("provider-health")
            .max_height(360.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Grid::new("provider-health-grid")
                    .striped(true)
                    .spacing(egui::vec2(8.0, 4.0))
                    // Spread the columns over the dialog width instead of
                    // leaving the right half empty.
                    .min_col_width((available - 5.0 * 8.0) / 6.0)
                    .show(ui, |ui| {
                        for label in ["Provider", "State", "Latency", "HTTP", "Route", "Detail"] {
                            ui.label(RichText::new(label).strong().color(p.text));
                        }
                        ui.end_row();
                        for result in &health.results {
                            ui.label(result.provider.as_str());
                            let tone = health_state_tone(&result.state);
                            ui.label(RichText::new(&result.state).color(tone_color(tone, p)));
                            ui.label(result.latency_label.as_str());
                            ui.label(
                                result
                                    .status_code
                                    .map_or_else(|| "—".to_owned(), |code| code.to_string()),
                            );
                            ui.label(result.route.as_str());
                            ui.add(egui::Label::new(result.detail.as_str()).truncate())
                                .on_hover_text(&result.detail);
                            ui.end_row();
                        }
                    });
            });
        ui.add_space(4.0);
        status_line(ui, p, &health.status);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let busy = state.busy;
                if ui
                    .add_enabled(!busy, crate::ui::primary_button("Retest", p))
                    .clicked()
                {
                    retest = true;
                }
                if ui.add(crate::ui::subtle_button("Close", p)).clicked() {
                    close = true;
                }
            });
        });
    }
    if retest {
        run_health_check(app, state);
    }
    if close {
        state.view = SettingsView::Main;
    }
}

fn tone_color(tone: StatusTone, p: &Palette) -> Color32 {
    match tone {
        StatusTone::Muted => p.muted,
        StatusTone::Success => p.success,
        StatusTone::Danger => p.danger,
        StatusTone::Accent => p.accent,
    }
}

// ---------------------------------------------------------------------------
// Network diagnostics report
// ---------------------------------------------------------------------------

fn diagnostics_view(ui: &mut egui::Ui, p: &Palette, state: &mut SettingsState) {
    ui.label(
        RichText::new("Network diagnostics")
            .size(15.0)
            .strong()
            .color(p.text),
    );
    ui.add_space(4.0);
    let mut copy: Option<String> = None;
    let mut close = false;
    if let Some(view) = &state.diagnostics {
        let mut report = view.report.clone();
        egui::ScrollArea::vertical()
            .id_salt("network-diagnostics")
            .max_height(380.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let _ = ui.add(
                    TextEdit::multiline(&mut report)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY)
                        .desired_rows(16)
                        .interactive(false),
                );
            });
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "DNS {} ms • HTTPS {} in {} ms",
                view.dns_latency_ms, view.status_code, view.http_latency_ms
            ))
            .size(11.5)
            .color(p.muted),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(crate::ui::primary_button("Close", p)).clicked() {
                    close = true;
                }
                let label = if state.diagnostics_copied {
                    "Copied"
                } else {
                    "Copy"
                };
                if ui.add(crate::ui::subtle_button(label, p)).clicked() {
                    copy = Some(view.report.clone());
                }
            });
        });
    }
    if let Some(text) = copy {
        ui.ctx().copy_text(text);
        state.diagnostics_copied = true;
    }
    if close {
        state.view = SettingsView::Main;
    }
}

// ---------------------------------------------------------------------------
// Encrypted settings backup
// ---------------------------------------------------------------------------

fn start_export(app: &mut App, state: &mut SettingsState) {
    // `ExportBackup_Click` persists the controls before capturing the backup.
    if !save_settings(app, state) {
        return;
    }
    state.backup = Some(Box::new(BackupState::default()));
    state.view = SettingsView::BackupExport;
}

fn start_import(app: &mut App, state: &mut SettingsState) {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Cloud Folder Browser backup (*.cfbackup)", &["cfbackup"])
        .add_filter("All files", &["*"])
        .pick_file()
    else {
        return;
    };
    match std::fs::read(&path) {
        Ok(data) => {
            state.backup = Some(Box::new(BackupState {
                data: Some(data),
                ..BackupState::default()
            }));
            state.view = SettingsView::BackupImport;
        }
        Err(error) => app.toast(format!("Could not read the backup: {error}"), true),
    }
}

fn backup_password_view(
    ui: &mut egui::Ui,
    p: &Palette,
    app: &mut App,
    state: &mut SettingsState,
    exporting: bool,
) {
    let (title, subtitle) = if exporting {
        (
            "Protect encrypted backup",
            "Accounts and passwords are encrypted with this password. It cannot be recovered.",
        )
    } else {
        (
            "Open encrypted backup",
            "Enter the password used when this backup was exported.",
        )
    };
    ui.label(RichText::new(title).size(15.0).strong().color(p.text));
    ui.label(RichText::new(subtitle).color(p.muted));
    ui.add_space(6.0);
    if let Some(backup) = &mut state.backup {
        field(ui, p, "Password", |ui| {
            let _ = ui.add_sized(
                [260.0, FIELD_HEIGHT],
                TextEdit::singleline(&mut backup.password).password(true),
            );
        });
        if exporting {
            field(ui, p, "Confirm", |ui| {
                let _ = ui.add_sized(
                    [260.0, FIELD_HEIGHT],
                    TextEdit::singleline(&mut backup.confirm).password(true),
                );
            });
        }
        if let Some(error) = &backup.error {
            ui.add_space(4.0);
            ui.colored_label(p.danger, error);
        }
    }
    ui.add_space(6.0);
    let (mut proceed, mut cancel) = (false, false);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let proceed_clicked = ui
                .add_enabled(
                    !state.busy,
                    crate::ui::primary_button(if exporting { "Export" } else { "Open" }, p),
                )
                .clicked();
            if proceed_clicked {
                proceed = true;
            }
            if ui
                .add_enabled(!state.busy, crate::ui::subtle_button("Cancel", p))
                .clicked()
            {
                cancel = true;
            }
        });
    });
    if proceed {
        if exporting {
            export_backup(app, state);
        } else {
            preview_import(app, state);
        }
    }
    if cancel {
        // A running export/preview must not report back into a closed view.
        state.backup_request = next_backup_request();
        state.backup_busy = false;
        state.sync_busy();
        state.backup = None;
        state.view = SettingsView::Main;
    }
}

/// Process-wide so a late event from a closed dialog cannot match the
/// request id of a newly opened one.
fn next_backup_request() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn export_backup(app: &mut App, state: &mut SettingsState) {
    let (password, problem) = match &state.backup {
        Some(backup) => (
            backup.password.clone(),
            backup_password_problem(&backup.password, Some(&backup.confirm)),
        ),
        None => return,
    };
    if let Some(problem) = problem {
        set_backup_error(state, problem);
        return;
    }
    let stamp = chrono::Local::now().format("%Y%m%d").to_string();
    let Some(path) = rfd::FileDialog::new()
        .set_file_name(backup_file_name(&stamp))
        .add_filter("Cloud Folder Browser backup (*.cfbackup)", &["cfbackup"])
        .save_file()
    else {
        return;
    };
    let service = match &app.service {
        Ok(service) => service,
        Err(error) => {
            set_backup_error(state, error.clone());
            return;
        }
    };
    if let Some(backup) = state.backup.as_mut() {
        backup.export_path = Some(path);
        backup.error = None;
    }
    state.backup_busy = true;
    state.busy = true;
    state.backup_request = next_backup_request();
    let request = state.backup_request;
    // The key derivation is deliberately slow; the result arrives as an
    // AppEvent::SettingsBackupExported.
    service.spawn_export_settings_backup(password, request);
}

fn preview_import(app: &mut App, state: &mut SettingsState) {
    let (data, password) = match &state.backup {
        Some(backup) => (backup.data.clone(), backup.password.clone()),
        None => return,
    };
    let Some(data) = data else { return };
    let service = match &app.service {
        Ok(service) => service,
        Err(error) => {
            set_backup_error(state, error.clone());
            return;
        }
    };
    state.backup_busy = true;
    state.busy = true;
    state.backup_request = next_backup_request();
    let request = state.backup_request;
    // Checking the password derives a key; keep it off the UI thread.
    service.spawn_preview_settings_backup(data, password, request);
}

fn import_confirm_view(ui: &mut egui::Ui, p: &Palette, app: &mut App, state: &mut SettingsState) {
    ui.label(
        RichText::new("Import encrypted backup")
            .size(15.0)
            .strong()
            .color(p.text),
    );
    ui.add_space(4.0);
    if let Some(message) = state
        .backup
        .as_ref()
        .and_then(|backup| backup.preview.as_ref())
        .map(|preview| backup_import_message(preview.account_count))
    {
        ui.label(message);
    }
    ui.label(
        RichText::new(
            "Local folder paths from the backup will be restored as saved. If a folder no longer exists, review it in the main window after import.",
        )
        .color(p.muted),
    );
    ui.label(RichText::new("Choose Cancel to keep your current setup unchanged.").color(p.muted));
    if let Some(error) = state
        .backup
        .as_ref()
        .and_then(|backup| backup.error.as_ref())
    {
        ui.add_space(4.0);
        ui.colored_label(p.danger, error);
    }
    ui.add_space(6.0);
    let (mut import, mut cancel) = (false, false);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let import_clicked = ui
                .add_enabled(!state.busy, crate::ui::primary_button("Import backup", p))
                .clicked();
            if import_clicked {
                import = true;
            }
            if ui
                .add_enabled(!state.busy, crate::ui::subtle_button("Cancel", p))
                .clicked()
            {
                cancel = true;
            }
        });
    });
    if import {
        confirm_import(app, state);
    }
    if cancel {
        // Drop any import already running: its late result must not be
        // applied on top of the dialog the user just dismissed.
        state.backup_request = next_backup_request();
        state.backup_busy = false;
        state.sync_busy();
        state.backup = None;
        state.view = SettingsView::Main;
    }
}

fn confirm_import(app: &mut App, state: &mut SettingsState) {
    if state.busy {
        return;
    }
    let (data, password) = match &state.backup {
        Some(backup) => (backup.data.clone(), backup.password.clone()),
        None => return,
    };
    let Some(data) = data else { return };
    let service = match &app.service {
        Ok(service) => service,
        Err(error) => {
            set_backup_error(state, error.clone());
            return;
        }
    };
    state.backup_busy = true;
    state.busy = true;
    state.backup_request = next_backup_request();
    let request = state.backup_request;
    // Decrypting and applying the backup derives a key; keep it off the UI
    // thread. AppEvent::SettingsBackupImported applies the snapshot.
    service.spawn_import_settings_backup(data, password, request);
}

fn set_backup_error(state: &mut SettingsState, error: String) {
    if let Some(backup) = &mut state.backup {
        backup.error = Some(error);
    }
}

/// Replaces the shell snapshot (repainting the main window behind the dialog)
/// and applies the imported theme, like `shell.setSnapshot` + `applyTheme`.
pub(crate) fn apply_imported_snapshot(ctx: &egui::Context, app: &mut App, snapshot: Snapshot) {
    let theme_mode = snapshot.theme_mode;
    app.set_snapshot(snapshot);
    app.set_theme_mode(ctx, theme_mode);
}

// ---------------------------------------------------------------------------
// Provider proxy rules
// ---------------------------------------------------------------------------

fn open_proxy_rules(app: &mut App, state: &mut SettingsState) {
    state.proxy_rules = Some(Box::new(load_proxy_rules(app)));
    state.view = SettingsView::ProxyRules;
}

fn load_proxy_rules(app: &App) -> ProxyRulesState {
    let result = match &app.service {
        Ok(service) => service
            .list_provider_proxy_rules()
            .and_then(|rules| {
                service
                    .list_provider_route_options()
                    .map(|options| (rules, options))
            })
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.clone()),
    };
    match result {
        Ok((rules, options)) => {
            let drafts: Vec<ProxyRuleDraft> = rules.iter().map(ProxyRuleDraft::from_view).collect();
            let selected = drafts.first().map(|draft| draft.route_key.clone());
            ProxyRulesState {
                drafts,
                options,
                selected,
                loaded: true,
                error: None,
                editor: None,
            }
        }
        Err(error) => ProxyRulesState {
            error: Some(error),
            loaded: false,
            ..ProxyRulesState::default()
        },
    }
}

fn proxy_rules_view(ui: &mut egui::Ui, p: &Palette, app: &mut App, state: &mut SettingsState) {
    if state.proxy_rules.is_none() {
        state.view = SettingsView::Main;
        return;
    }
    let mut editor = state
        .proxy_rules
        .as_mut()
        .and_then(|rules| rules.editor.take());
    if let Some(editor_state) = &mut editor {
        let Some(rules) = state.proxy_rules.as_mut() else {
            return;
        };
        let done = proxy_rule_editor(ui, p, rules, editor_state);
        if !done {
            rules.editor = Some(editor_state.clone());
        }
        return;
    }
    let mut close = false;
    if let Some(rules) = state.proxy_rules.as_mut() {
        close = proxy_rules_list(ui, p, app, rules);
    }
    if close {
        state.view = SettingsView::Main;
    }
}

fn proxy_rules_list(
    ui: &mut egui::Ui,
    p: &Palette,
    app: &mut App,
    rules: &mut ProxyRulesState,
) -> bool {
    ui.label(
        RichText::new("Provider proxy rules")
            .size(15.0)
            .strong()
            .color(p.text),
    );
    ui.label(
        RichText::new(
            "A provider rule overrides the global proxy. Providers without a rule keep the global setting.",
        )
        .color(p.muted),
    );
    ui.add_space(6.0);

    let mut clicked: Option<String> = None;
    let mut edit_request: Option<String> = None;
    egui::ScrollArea::vertical()
        .id_salt("proxy-rules")
        .max_height(320.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let available = ui.available_width();
            egui::Grid::new("proxy-rules-grid")
                .striped(true)
                .spacing(egui::vec2(8.0, 4.0))
                // Spread the columns over the dialog width.
                .min_col_width((available - 3.0 * 8.0) / 4.0)
                .show(ui, |ui| {
                    for label in ["Provider", "Mode", "Proxy", "Auth"] {
                        ui.label(RichText::new(label).strong().color(p.text));
                    }
                    ui.end_row();
                    if rules.drafts.is_empty() {
                        ui.label(
                            RichText::new("No proxy rules yet - use Add rule.").color(p.muted),
                        );
                        ui.end_row();
                    }
                    for draft in sorted_drafts(&rules.drafts) {
                        let selected = rules.selected.as_deref() == Some(draft.route_key.as_str());
                        let key = draft.route_key.clone();
                        for (index, cell) in draft.table_cells().into_iter().enumerate() {
                            let response = ui.selectable_label(selected, cell);
                            if response.clicked() {
                                clicked = Some(key.clone());
                            }
                            if index == 0 && response.double_clicked() {
                                edit_request = Some(key.clone());
                            }
                        }
                        ui.end_row();
                    }
                });
        });
    if let Some(key) = clicked {
        rules.selected = Some(key);
    }
    if let Some(key) = edit_request
        && let Some(existing) = rules
            .drafts
            .iter()
            .find(|draft| draft.route_key == key)
            .cloned()
    {
        open_proxy_rule_editor(rules, Some(&existing));
    }
    if let Some(error) = &rules.error {
        ui.add_space(4.0);
        ui.colored_label(p.danger, error);
    }
    ui.add_space(6.0);
    let (mut add, mut edit, mut remove, mut done) = (false, false, false, false);
    let has_selection = rules.selected.is_some();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(rules.loaded, crate::ui::subtle_button("Add rule", p))
            .clicked()
        {
            add = true;
        }
        if ui
            .add_enabled(has_selection, crate::ui::subtle_button("Edit", p))
            .clicked()
        {
            edit = true;
        }
        if ui
            .add_enabled(has_selection, crate::ui::subtle_button("Remove", p))
            .clicked()
        {
            remove = true;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(crate::ui::primary_button("Done", p)).clicked() {
                done = true;
            }
        });
    });
    if add {
        open_proxy_rule_editor(rules, None);
    } else if edit {
        let existing = rules.selected.clone().and_then(|key| {
            rules
                .drafts
                .iter()
                .find(|draft| draft.route_key == key)
                .cloned()
        });
        if let Some(existing) = existing {
            open_proxy_rule_editor(rules, Some(&existing));
        }
    } else if remove && let Some(key) = rules.selected.take() {
        rules.drafts.retain(|draft| draft.route_key != key);
    }
    if done {
        if !rules.loaded {
            if rules.error.is_none() {
                rules.error = Some("Proxy rules are still loading.".into());
            }
        } else if save_proxy_rules(app, rules) {
            return true;
        }
    }
    false
}

fn sorted_drafts(drafts: &[ProxyRuleDraft]) -> Vec<&ProxyRuleDraft> {
    let mut sorted: Vec<&ProxyRuleDraft> = drafts.iter().collect();
    sorted.sort_by(|a, b| {
        a.route_name
            .to_ascii_lowercase()
            .cmp(&b.route_name.to_ascii_lowercase())
            .then_with(|| a.route_key.cmp(&b.route_key))
    });
    sorted
}

fn save_proxy_rules(app: &mut App, rules: &mut ProxyRulesState) -> bool {
    let inputs: Vec<ProviderProxyRuleInput> =
        rules.drafts.iter().map(ProxyRuleDraft::to_input).collect();
    let result = match &app.service {
        Ok(service) => service
            .save_provider_proxy_rules(inputs)
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.clone()),
    };
    match result {
        Ok(views) => {
            rules.drafts = views.iter().map(ProxyRuleDraft::from_view).collect();
            rules.error = None;
            true
        }
        Err(error) => {
            rules.error = Some(format!("Invalid proxy rule: {error}"));
            false
        }
    }
}

fn open_proxy_rule_editor(rules: &mut ProxyRulesState, existing: Option<&ProxyRuleDraft>) {
    let route_key = existing
        .map(|draft| draft.route_key.clone())
        .or_else(|| {
            rules
                .options
                .iter()
                .find(|option| {
                    !rules
                        .drafts
                        .iter()
                        .any(|draft| draft.route_key.eq_ignore_ascii_case(&option.key))
                })
                .map(|option| option.key.clone())
        })
        .or_else(|| rules.options.first().map(|option| option.key.clone()))
        .unwrap_or_default();
    rules.editor = Some(ProxyRuleEditorState {
        existing_key: existing.map(|draft| draft.route_key.clone()),
        route_key,
        mode: existing.map_or(2, |draft| draft.mode),
        proxy_url: existing
            .map(|draft| draft.proxy_url.clone())
            .unwrap_or_default(),
        username: existing
            .map(|draft| draft.username.clone())
            .unwrap_or_default(),
        password: String::new(),
        has_password: existing.is_some_and(|draft| draft.has_password),
        bypass_local: existing.is_none_or(|draft| draft.bypass_local),
        error: None,
    });
}

fn proxy_rule_editor(
    ui: &mut egui::Ui,
    p: &Palette,
    rules: &mut ProxyRulesState,
    editor: &mut ProxyRuleEditorState,
) -> bool {
    let existing = editor.existing_key.is_some();
    ui.label(
        RichText::new(if existing {
            "Edit proxy rule"
        } else {
            "Add proxy rule"
        })
        .size(15.0)
        .strong()
        .color(p.text),
    );
    ui.separator();
    let provider_options: Vec<ProviderRouteOption> = if existing {
        rules
            .options
            .iter()
            .filter(|option| editor.existing_key.as_ref() == Some(&option.key))
            .cloned()
            .collect()
    } else {
        rules
            .options
            .iter()
            .filter(|option| {
                !rules
                    .drafts
                    .iter()
                    .any(|draft| draft.route_key.eq_ignore_ascii_case(&option.key))
            })
            .cloned()
            .collect()
    };
    field(ui, p, "Provider", |ui| {
        let selected = provider_options
            .iter()
            .find(|option| option.key == editor.route_key)
            .map(|option| option.name.clone())
            .unwrap_or_default();
        ui.add_enabled_ui(!existing, |ui| {
            egui::ComboBox::from_id_salt("proxy-rule-provider")
                .width(240.0)
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for option in &provider_options {
                        ui.selectable_value(
                            &mut editor.route_key,
                            option.key.clone(),
                            &option.name,
                        );
                    }
                });
        });
    });
    field(ui, p, "Mode", |ui| {
        combo_u8(
            ui,
            "proxy-rule-mode",
            &mut editor.mode,
            &RULE_MODE_LABELS,
            160.0,
        );
    });
    let custom = editor.mode == 2;
    field(ui, p, "Proxy URL", |ui| {
        let _ = ui.add_enabled(custom, TextEdit::singleline(&mut editor.proxy_url));
    });
    field(ui, p, "Username", |ui| {
        let _ = ui.add_enabled(custom, TextEdit::singleline(&mut editor.username));
    });
    field(ui, p, "Password", |ui| {
        let hint = if editor.has_password {
            "Stored password (leave blank to keep)"
        } else {
            ""
        };
        let _ = ui.add_enabled(
            custom,
            TextEdit::singleline(&mut editor.password)
                .password(true)
                .hint_text(hint),
        );
    });
    ui.add_enabled(
        custom,
        egui::Checkbox::new(&mut editor.bypass_local, "Bypass proxy for local addresses"),
    );
    if let Some(error) = &editor.error {
        ui.add_space(4.0);
        ui.colored_label(p.danger, error);
    }
    ui.add_space(6.0);
    let mut done = false;
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(crate::ui::primary_button("Save", p)).clicked()
                && save_proxy_rule(rules, editor)
            {
                done = true;
            }
            if ui.add(crate::ui::subtle_button("Cancel", p)).clicked() {
                done = true;
            }
        });
    });
    done
}

/// `ProviderProxyRuleEditorForm.SaveRule`: one rule per provider, a custom
/// proxy needs a URL, and a blank password keeps the stored one.
fn save_proxy_rule(rules: &mut ProxyRulesState, editor: &mut ProxyRuleEditorState) -> bool {
    if editor.existing_key.is_none()
        && rules
            .drafts
            .iter()
            .any(|draft| draft.route_key.eq_ignore_ascii_case(&editor.route_key))
    {
        editor.error = Some("That provider already has a proxy rule.".into());
        return false;
    }
    if editor.mode == 2 && editor.proxy_url.trim().is_empty() {
        editor.error = Some(INVALID_PROXY_URL_MESSAGE.into());
        return false;
    }
    let route_name = rules
        .options
        .iter()
        .find(|option| option.key == editor.route_key)
        .map(|option| option.name.clone())
        .unwrap_or_else(|| editor.route_key.clone());
    let draft = ProxyRuleDraft {
        route_key: editor.route_key.clone(),
        route_name,
        mode: editor.mode,
        proxy_url: editor.proxy_url.trim().to_owned(),
        username: editor.username.trim().to_owned(),
        has_password: editor.has_password || !editor.password.is_empty(),
        bypass_local: editor.bypass_local,
        password: if editor.password.is_empty() {
            None
        } else {
            Some(editor.password.clone())
        },
    };
    match &editor.existing_key {
        Some(key) => {
            if let Some(slot) = rules
                .drafts
                .iter_mut()
                .find(|draft| draft.route_key.eq_ignore_ascii_case(key))
            {
                *slot = draft;
            } else {
                rules.drafts.push(draft);
            }
        }
        None => {
            let key = draft.route_key.clone();
            rules
                .drafts
                .retain(|existing| !existing.route_key.eq_ignore_ascii_case(&key));
            rules.drafts.push(draft);
        }
    }
    rules.selected = Some(editor.route_key.clone());
    editor.error = None;
    true
}

// ---------------------------------------------------------------------------
// Shared widgets
// ---------------------------------------------------------------------------

fn card_grid(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui, &mut egui::Ui)) {
    ui.columns(2, |columns| {
        let (left, right) = columns.split_at_mut(1);
        add(&mut left[0], &mut right[0]);
    });
}

fn card(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    subtitle: &str,
    add: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(p.surface)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(13.5).strong().color(p.text));
            ui.label(RichText::new(subtitle).size(11.5).color(p.muted));
            ui.add_space(6.0);
            add(ui);
        });
}

fn field(ui: &mut egui::Ui, p: &Palette, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [LABEL_WIDTH, FIELD_HEIGHT],
            egui::Label::new(RichText::new(label).color(p.text)).truncate(),
        );
        add(ui);
    });
    ui.add_space(2.0);
}

fn note(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(text).size(11.5).color(p.muted));
}

fn status_line(ui: &mut egui::Ui, p: &Palette, status: &StatusLine) {
    ui.label(
        RichText::new(&status.text)
            .size(11.5)
            .color(status.color(p)),
    );
}

fn combo_u8(
    ui: &mut egui::Ui,
    id_salt: &str,
    value: &mut u8,
    labels: &[&'static str],
    width: f32,
) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(id_salt)
        .width(width)
        .selected_text(label_at(labels, *value))
        .show_ui(ui, |ui| {
            for (index, label) in labels.iter().enumerate() {
                let index = u8::try_from(index).unwrap_or(u8::MAX);
                if ui.selectable_value(value, index, *label).changed() {
                    changed = true;
                }
            }
        });
    changed
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NetworkTestResult, RouteKind, ThemeMode};

    fn fixture_snapshot() -> Result<Snapshot, Box<dyn std::error::Error>> {
        Ok(serde_json::from_str(include_str!(
            "../../../tests/fixtures/snapshot.json"
        ))?)
    }

    fn test_app(snapshot: Snapshot) -> App {
        let (sink, rx) = crate::events::EventSink::new(egui::Context::default());
        drop(sink);
        App::from_parts(Err("test service".into()), Some(snapshot), rx)
    }

    fn route(id: &str, name: &str) -> RouteOption {
        RouteOption {
            id: id.into(),
            name: name.into(),
            kind: RouteKind::Automatic,
        }
    }

    fn health(state: &str) -> ProviderHealthResultView {
        ProviderHealthResultView {
            provider: "MEGA".into(),
            state: state.into(),
            latency_label: "10 ms".into(),
            latency_ms: 10,
            status_code: Some(200),
            route: "direct".into(),
            detail: String::new(),
        }
    }

    fn rules_state() -> ProxyRulesState {
        ProxyRulesState {
            drafts: vec![ProxyRuleDraft {
                route_key: "Mega".into(),
                route_name: "MEGA".into(),
                mode: 2,
                proxy_url: "http://127.0.0.1:8080".into(),
                username: "user".into(),
                has_password: true,
                bypass_local: true,
                password: None,
            }],
            options: vec![
                ProviderRouteOption {
                    key: "Mega".into(),
                    name: "MEGA".into(),
                },
                ProviderRouteOption {
                    key: "WebDav".into(),
                    name: "WebDAV".into(),
                },
            ],
            selected: Some("Mega".into()),
            loaded: true,
            error: None,
            editor: None,
        }
    }

    fn editor_for(rules: &mut ProxyRulesState, key: &str) -> ProxyRuleEditorState {
        let existing = rules
            .drafts
            .iter()
            .find(|draft| draft.route_key == key)
            .cloned();
        open_proxy_rule_editor(rules, existing.as_ref());
        rules.editor.take().unwrap_or_default()
    }

    #[test]
    fn a_finishing_network_test_does_not_clear_a_backup_busy_state()
    -> Result<(), Box<dyn std::error::Error>> {
        let app = test_app(fixture_snapshot()?);
        let mut state = SettingsState::new(&app);
        state.backup_busy = true;
        state.network_request = 1;
        state.sync_busy();
        state.network_request = 0;
        state.sync_busy();
        assert!(state.busy, "the backup is still running");
        Ok(())
    }

    #[test]
    fn request_matching_covers_each_background_operation() -> Result<(), Box<dyn std::error::Error>>
    {
        let app = test_app(fixture_snapshot()?);
        let mut state = SettingsState::new(&app);
        state.network_request = 4;
        state.backup_request = 9;
        assert!(state.matches_request(4));
        assert!(state.matches_request(9));
        assert!(!state.matches_request(0));
        assert!(!state.matches_request(5));
        Ok(())
    }

    #[test]
    fn a_removed_preferred_route_falls_back_to_automatic() {
        let routes = vec![RouteOption {
            id: cfb_net::route_ids::AUTOMATIC.to_owned(),
            name: "Automatic".to_owned(),
            kind: crate::model::RouteKind::Automatic,
        }];
        let mut id = "debrid:gone".to_owned();
        normalize_preferred_route(&mut id, &routes);
        assert_eq!(id, cfb_net::route_ids::AUTOMATIC);
    }

    #[test]
    fn backup_password_length_counts_utf16_units_like_the_reference() {
        assert_eq!(backup_password_problem("🔑🔑🔑🔑", Some("🔑🔑🔑🔑")), None);
        assert!(backup_password_problem("🔑🔑🔑", None).is_some());
    }

    #[test]
    fn backup_request_ids_do_not_restart_per_dialog() {
        assert_ne!(super::next_backup_request(), super::next_backup_request());
    }

    #[test]
    fn settings_state_starts_from_the_snapshot_and_keeps_saved_passwords()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut snapshot = fixture_snapshot()?;
        snapshot.settings.proxy_password = "proxy-secret".into();
        snapshot.settings.archive_password = "zip-secret".into();
        let app = test_app(snapshot);
        let state = SettingsState::new(&app);
        assert_eq!(state.draft.proxy_password, "proxy-secret");
        assert_eq!(state.draft.archive_password, "zip-secret");
        assert_eq!(state.tab, SettingsTab::Downloads);
        assert_eq!(state.view, SettingsView::Main);
        assert_eq!(
            state.network_status,
            StatusLine::muted("Test DNS and HTTPS with these settings.")
        );
        assert_eq!(
            state.flare_status,
            StatusLine::muted("Direct mode is active")
        );
        Ok(())
    }

    #[test]
    fn the_draft_preserves_fields_the_dialog_does_not_edit() {
        let settings = Settings {
            theme_mode: ThemeMode::Dark,
            use_progress_bar: false,
            preferred_debrid_route_id: "direct".into(),
            fog_link_address: "https://foglink.example/".into(),
            last_sync_folder_path: "D:\\Sync".into(),
            ..Settings::default()
        };
        let state = SettingsState::from_settings(settings.clone());
        assert_eq!(state.draft, settings);
    }

    #[test]
    fn file_size_and_remote_checksum_flags_stay_independent() {
        let settings = Settings {
            check_downloaded_file_size: true,
            remote_checksum_validation_enabled: false,
            ..Settings::default()
        };
        let mut state = SettingsState::from_settings(settings);
        state.draft.remote_checksum_validation_enabled = true;
        assert!(state.draft.check_downloaded_file_size);
        state.draft.check_downloaded_file_size = false;
        assert!(state.draft.remote_checksum_validation_enabled);
    }

    #[test]
    fn applying_an_imported_snapshot_repaints_the_main_window()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut imported = fixture_snapshot()?;
        imported.local_folder_path = "C:\\Imported folder".into();
        imported.settings.maximum_downloads = 9;
        let mut app = test_app(fixture_snapshot()?);
        let ctx = egui::Context::default();
        apply_imported_snapshot(&ctx, &mut app, imported);
        let Some(snapshot) = app.snapshot.as_ref() else {
            return Err("snapshot missing".into());
        };
        assert_eq!(snapshot.settings.maximum_downloads, 9);
        assert_eq!(snapshot.local_folder_path, "C:\\Imported folder");
        assert_eq!(app.main.local_path, "C:\\Imported folder");
        Ok(())
    }

    #[test]
    fn combo_labels_match_the_settings_helpers() {
        for (index, expected) in DNS_PROVIDER_LABELS.iter().enumerate() {
            let index = u8::try_from(index).unwrap_or(u8::MAX);
            let settings = Settings {
                dns_provider: index,
                ..Settings::default()
            };
            assert_eq!(settings.dns_provider_label(), *expected);
            assert_eq!(label_at(&DNS_PROVIDER_LABELS, index), *expected);
        }
        for (index, expected) in DNS_TRANSPORT_LABELS.iter().enumerate() {
            let index = u8::try_from(index).unwrap_or(u8::MAX);
            let settings = Settings {
                dns_transport: index,
                ..Settings::default()
            };
            assert_eq!(settings.dns_transport_label(), *expected);
            assert_eq!(label_at(&DNS_TRANSPORT_LABELS, index), *expected);
        }
        assert_eq!(label_at(&OVERWRITE_LABELS, 0), "None");
        assert_eq!(label_at(&OVERWRITE_LABELS, 3), "Ask");
        assert_eq!(label_at(&PROXY_MODE_LABELS, 2), "Custom proxy");
        assert_eq!(rule_mode_label(1), "System");
        assert_eq!(label_at(&OVERWRITE_LABELS, 9), "");
    }

    #[test]
    fn dns_endpoint_hint_follows_the_transport() {
        assert_eq!(dns_endpoint_hint(0), "IP address or IP:port");
        assert_eq!(dns_endpoint_hint(1), "https://dns.example/dns-query");
        assert_eq!(dns_endpoint_hint(2), "dns.example:853");
        assert_eq!(dns_endpoint_hint(9), "IP address or IP:port");
    }

    #[test]
    fn network_controls_enable_like_the_winforms_form() {
        assert!(!custom_dns_enabled(0));
        assert!(!custom_dns_enabled(4));
        assert!(custom_dns_enabled(5));
        assert!(!dns_transport_enabled(0));
        assert!(dns_transport_enabled(1));
        assert!(dns_transport_enabled(5));
        assert!(!proxy_details_enabled(1));
        assert!(proxy_details_enabled(2));
    }

    #[test]
    fn the_default_settings_pass_validation() {
        assert_eq!(validate_draft(&Settings::default()), None);
    }

    #[test]
    fn validation_matches_the_backend_messages() {
        let cases: [(Settings, &str); 12] = [
            (
                Settings {
                    maximum_downloads: 0,
                    ..Settings::default()
                },
                "Concurrent downloads must be between 1 and 32.",
            ),
            (
                Settings {
                    maximum_downloads: 33,
                    ..Settings::default()
                },
                "Concurrent downloads must be between 1 and 32.",
            ),
            (
                Settings {
                    maximum_segments_per_file: 9,
                    ..Settings::default()
                },
                "Segments per large file must be between 1 and 8.",
            ),
            (
                Settings {
                    maximum_downloads_per_host: 0,
                    ..Settings::default()
                },
                "Downloads per host must be between 1 and 32.",
            ),
            (
                Settings {
                    overwrite_mode: 4,
                    ..Settings::default()
                },
                "A selected network/download mode is unknown.",
            ),
            (
                Settings {
                    dns_provider: 5,
                    custom_dns_server: "   ".into(),
                    ..Settings::default()
                },
                "Enter a custom DNS endpoint.",
            ),
            (
                Settings {
                    dns_transport: 3,
                    ..Settings::default()
                },
                "A selected network/download mode is unknown.",
            ),
            (
                Settings {
                    proxy_mode: 3,
                    ..Settings::default()
                },
                "Unknown proxy mode.",
            ),
            (
                Settings {
                    connect_timeout_seconds: 4,
                    ..Settings::default()
                },
                "The connect timeout must be between 5 and 120 seconds.",
            ),
            (
                Settings {
                    connect_timeout_seconds: 121,
                    ..Settings::default()
                },
                "The connect timeout must be between 5 and 120 seconds.",
            ),
            (
                Settings {
                    check_file_size_error: -0.1,
                    ..Settings::default()
                },
                "The accepted size ratio must be between 0 and 1.",
            ),
            (
                Settings {
                    check_file_size_error: 1.1,
                    ..Settings::default()
                },
                "The accepted size ratio must be between 0 and 1.",
            ),
        ];
        for (settings, expected) in cases {
            assert_eq!(validate_draft(&settings).as_deref(), Some(expected));
        }
        let custom = Settings {
            dns_provider: 5,
            custom_dns_server: "1.1.1.1".into(),
            ..Settings::default()
        };
        assert_eq!(validate_draft(&custom), None);
    }

    #[test]
    fn backup_passwords_must_be_long_and_match() {
        assert_eq!(
            backup_password_problem("short", Some("short")).as_deref(),
            Some("Password too short: Use at least 8 characters.")
        );
        assert_eq!(
            backup_password_problem("long-enough", Some("different")).as_deref(),
            Some("Check password: The passwords do not match.")
        );
        assert_eq!(
            backup_password_problem("long-enough", Some("long-enough")),
            None
        );
        // Import has no confirmation field.
        assert_eq!(backup_password_problem("long-enough", None), None);
    }

    #[test]
    fn backup_file_name_matches_the_winforms_format() {
        assert_eq!(
            backup_file_name("20261216"),
            "CloudFolderBrowser-backup-20261216.cfbackup"
        );
    }

    #[test]
    fn backup_preview_maps_to_the_confirmation_text() {
        let preview = BackupPreview { account_count: 2 };
        let message = backup_import_message(preview.account_count);
        assert!(
            message.contains("replace current settings, saved shares, and provider proxy rules")
        );
        assert!(message.contains("merge 2 account(s)"));
    }

    #[test]
    fn network_ready_status_matches_the_winforms_text() {
        let view = NetworkDiagnosticsView {
            report: "report".into(),
            dns_latency_ms: 12,
            http_latency_ms: 34,
            status_code: 200,
            resolved_addresses: vec!["93.184.216.34".into()],
        };
        assert_eq!(
            network_ready_text(&view),
            "Ready — DNS 12 ms; HTTPS 200 in 34 ms"
        );
        let result = NetworkTestResult::default();
        assert!(!result.ok);
    }

    #[test]
    fn provider_health_summary_counts_each_state() {
        assert_eq!(
            provider_health_status(&[
                health("Online"),
                health("Online"),
                health("Degraded"),
                health("Offline"),
            ]),
            StatusLine {
                text: "2 online • 1 degraded • 1 unreachable".into(),
                tone: StatusTone::Danger,
            }
        );
        assert_eq!(
            provider_health_status(&[health("Online")]).tone,
            StatusTone::Success
        );
        assert_eq!(
            provider_health_status(&[health("Degraded")]).tone,
            StatusTone::Muted
        );
        assert_eq!(health_state_tone("Online"), StatusTone::Success);
        assert_eq!(health_state_tone("Degraded"), StatusTone::Accent);
        assert_eq!(health_state_tone("Offline"), StatusTone::Danger);
        assert_eq!(health_state_tone("something else"), StatusTone::Danger);
    }

    #[test]
    fn route_selection_falls_back_like_the_winforms_combo() {
        let routes = [route("auto", "Automatic"), route("direct", "Direct")];
        assert_eq!(selected_route_name(&routes, "direct"), "Direct");
        assert_eq!(selected_route_name(&routes, "missing"), "Automatic");
        assert_eq!(selected_route_name(&[], "direct"), "Automatic");
    }

    #[test]
    fn proxy_rule_drafts_round_trip_the_backend_view() {
        let view = ProviderProxyRuleView {
            route_key: "Mega".into(),
            route_name: "MEGA".into(),
            mode: 2,
            proxy_url: "http://127.0.0.1:8080".into(),
            username: "u".into(),
            has_password: true,
            bypass_local: false,
        };
        let draft = ProxyRuleDraft::from_view(&view);
        assert_eq!(draft.password, None);
        assert!(draft.has_password);
        let input = draft.to_input();
        assert_eq!(input.route_key, view.route_key);
        assert_eq!(input.mode, view.mode);
        assert_eq!(input.proxy_url, view.proxy_url);
        assert_eq!(input.username, view.username);
        assert_eq!(input.password, None);
        assert!(!input.bypass_local);
    }

    #[test]
    fn proxy_rule_table_matches_the_listview() {
        let mut draft = rules_state().drafts[0].clone();
        assert_eq!(
            draft.table_cells(),
            [
                "MEGA".to_owned(),
                "Custom".to_owned(),
                "http://127.0.0.1:8080".to_owned(),
                "Yes".to_owned()
            ]
        );
        draft.mode = 0;
        assert_eq!(draft.table_cells()[2], "—");
        draft.username.clear();
        assert_eq!(draft.table_cells()[3], "No");
    }

    #[test]
    fn proxy_rules_are_sorted_by_provider_name() {
        let mut rules = rules_state();
        rules.drafts.push(ProxyRuleDraft {
            route_key: "Yandex".into(),
            route_name: "Yandex Disk".into(),
            ..rules.drafts[0].clone()
        });
        let names: Vec<String> = sorted_drafts(&rules.drafts)
            .into_iter()
            .map(|draft| draft.route_name.clone())
            .collect();
        assert_eq!(names, ["MEGA", "Yandex Disk"]);
    }

    #[test]
    fn a_blank_password_keeps_the_stored_one() {
        let mut rules = rules_state();
        let mut editor = editor_for(&mut rules, "Mega");
        editor.password.clear();
        assert!(save_proxy_rule(&mut rules, &mut editor));
        assert_eq!(rules.drafts[0].password, None);
        assert!(rules.drafts[0].has_password);
        rules.editor = None;
        let mut editor = editor_for(&mut rules, "Mega");
        editor.password = "new-secret".into();
        assert!(save_proxy_rule(&mut rules, &mut editor));
        assert_eq!(rules.drafts[0].password.as_deref(), Some("new-secret"));
        assert!(rules.drafts[0].has_password);
    }

    #[test]
    fn proxy_rule_editor_rejects_a_duplicate_provider() {
        let mut rules = rules_state();
        let mut editor = ProxyRuleEditorState {
            existing_key: None,
            route_key: "mega".into(),
            mode: 2,
            proxy_url: "http://127.0.0.1:8080".into(),
            ..ProxyRuleEditorState::default()
        };
        assert!(!save_proxy_rule(&mut rules, &mut editor));
        assert_eq!(
            editor.error.as_deref(),
            Some("That provider already has a proxy rule.")
        );
        assert_eq!(rules.drafts.len(), 1);
    }

    #[test]
    fn proxy_rule_editor_requires_a_url_for_custom_mode() {
        let mut rules = rules_state();
        let mut editor = ProxyRuleEditorState {
            existing_key: None,
            route_key: "WebDav".into(),
            mode: 2,
            proxy_url: "   ".into(),
            ..ProxyRuleEditorState::default()
        };
        assert!(!save_proxy_rule(&mut rules, &mut editor));
        assert_eq!(editor.error.as_deref(), Some(INVALID_PROXY_URL_MESSAGE));
        // Direct mode does not need a URL.
        editor.mode = 0;
        assert!(save_proxy_rule(&mut rules, &mut editor));
        assert_eq!(rules.drafts.len(), 2);
    }

    #[test]
    fn proxy_rule_editor_replaces_the_edited_rule() {
        let mut rules = rules_state();
        let mut editor = editor_for(&mut rules, "Mega");
        editor.proxy_url = "socks5://127.0.0.1:1080".into();
        assert!(save_proxy_rule(&mut rules, &mut editor));
        assert_eq!(rules.drafts.len(), 1);
        assert_eq!(rules.drafts[0].proxy_url, "socks5://127.0.0.1:1080");
        assert_eq!(rules.selected.as_deref(), Some("Mega"));
    }

    #[test]
    fn settings_dialog_renders_and_cancel_closes_it() -> Result<(), Box<dyn std::error::Error>> {
        use egui_kittest::{Harness, kittest::Queryable};

        let app = test_app(fixture_snapshot()?);
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1180.0, 780.0))
            .build_eframe(move |cc| {
                crate::theme::fonts::install_fonts(&cc.egui_ctx);
                app
            });
        harness.run_steps(4);
        harness.get_by_label("Settings").click();
        // The modal is an anchored area: its size is only known after the
        // first frame, so settle the layout before clicking inside it.
        harness.run_steps(3);
        for label in [
            "Downloads",
            "DNS and proxy",
            "Advanced",
            "Download behavior",
            "File verification",
        ] {
            harness.get_by_label(label);
        }
        harness.get_by_label("Cancel").click_accesskit();
        harness.run_steps(4);
        assert!(harness.state().dialogs.is_empty());
        Ok(())
    }
}
