//! Events sent from background work to the egui UI thread.

use egui::Context;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::backend::DownloadProgressEvent;
use crate::model::{
    ComparisonOutcome, FlareSolverrTestResult, NetworkDiagnosticsView, ProviderHealthResultView,
    Snapshot,
};

/// The kind of secret a provider is asking for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialKindView {
    Password,
    Login,
}

/// A credential prompt raised by a provider while it runs in the background.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialRequest {
    pub id: String,
    pub provider: String,
    pub share: String,
    pub kind: CredentialKindView,
}

#[derive(Clone, Debug)]
pub struct OverwriteRequest {
    pub destination: String,
    pub decision: tokio::sync::mpsc::Sender<bool>,
}

#[derive(Clone, Debug)]
pub enum AppEvent {
    DownloadProgress(DownloadProgressEvent),
    OverwriteRequested(OverwriteRequest),
    CredentialRequest(CredentialRequest),
    CredentialRequestCancelled {
        id: String,
    },
    /// Result of an async share load.
    ShareConnected {
        request_id: u64,
        share_id: String,
        result: Result<Box<Snapshot>, String>,
    },
    /// Result of an async folder comparison.
    ComparisonReady {
        request_id: u64,
        result: Result<ComparisonOutcome, String>,
    },
    /// Result of the settings network diagnostics.
    NetworkDiagnosticsReady {
        request_id: u64,
        result: Result<NetworkDiagnosticsView, String>,
    },
    /// Result of a provider health check.
    ProviderHealthReady {
        request_id: u64,
        result: Result<Vec<ProviderHealthResultView>, String>,
    },
    /// Result of a FlareSolverr probe.
    FlareSolverrReady {
        request_id: u64,
        result: Result<FlareSolverrTestResult, String>,
    },
    /// Result of encrypting a FogLink URL.
    FogLinkEncrypted {
        request_id: u64,
        result: Result<String, String>,
    },
    /// Result of selecting or rescanning the local folder.
    LocalFolderChanged {
        request_id: u64,
        result: Result<Box<Snapshot>, String>,
    },
    /// Result of saving (and validating) a cloud account.
    AccountSaved {
        request_id: u64,
        result: Result<Vec<crate::model::Account>, String>,
    },
    /// Result of a confirmed cloud-storage import.
    CloudImportReady {
        request_id: u64,
        result: Result<crate::model::CloudImportResult, String>,
    },
    /// Result of building the transfer queue in the background.
    TransfersStarted {
        request_id: u64,
        result: Result<crate::model::StartedTransfers, String>,
    },
    /// Result of encrypting a settings backup (the key derivation is slow).
    SettingsBackupExported {
        request_id: u64,
        result: Result<Vec<u8>, String>,
    },
    /// Result of previewing an encrypted settings backup.
    SettingsBackupPreviewed {
        request_id: u64,
        result: Result<crate::model::BackupPreview, String>,
    },
    /// Result of importing an encrypted settings backup.
    SettingsBackupImported {
        request_id: u64,
        result: Result<Box<Snapshot>, String>,
    },
}

/// Cloneable handle used by background tasks to reach the UI.
///
/// Sending an event also wakes egui, which otherwise only repaints on input.
#[derive(Clone)]
pub struct EventSink {
    tx: UnboundedSender<AppEvent>,
    ctx: Context,
}

impl EventSink {
    pub fn new(ctx: Context) -> (Self, UnboundedReceiver<AppEvent>) {
        let (tx, rx) = unbounded_channel();
        (Self { tx, ctx }, rx)
    }

    pub fn send(&self, event: AppEvent) {
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }

    pub async fn request_overwrite(&self, destination: String) -> bool {
        let (decision, mut response) = tokio::sync::mpsc::channel(1);
        self.send(AppEvent::OverwriteRequested(OverwriteRequest {
            destination,
            decision,
        }));
        response.recv().await.unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::{AppEvent, EventSink};

    #[test]
    fn send_delivers_and_keeps_order() {
        let (sink, mut rx) = EventSink::new(egui::Context::default());
        sink.send(AppEvent::CredentialRequestCancelled { id: "a".into() });
        sink.send(AppEvent::CredentialRequestCancelled { id: "b".into() });
        let mut ids = Vec::new();
        while let Ok(event) = rx.try_recv() {
            if let AppEvent::CredentialRequestCancelled { id } = event {
                ids.push(id);
            }
        }
        assert_eq!(ids, ["a", "b"]);
    }
}
