use std::{collections::HashMap, sync::Mutex, time::Duration};

use cfb_providers::{BoxFuture, CredentialBroker, CredentialPrompt, Credentials};
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CredentialRequestEvent<'a> {
    id: &'a str,
    provider: &'a str,
    share: &'a str,
    kind: &'static str,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CredentialRequestCancelledEvent<'a> {
    id: &'a str,
}

pub struct TauriCredentialBroker {
    app: AppHandle,
    pending: Mutex<HashMap<String, oneshot::Sender<Option<Credentials>>>>,
}

#[cfg(test)]
mod tests {
    use super::{CredentialWaitError, remove_pending, wait_for_credentials};
    use cfb_providers::Credentials;
    use std::{collections::HashMap, sync::Mutex, time::Duration};
    use tokio::sync::oneshot;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn cancellation_interrupts_and_cleans_up_a_pending_credential_request() {
        let cancellation = CancellationToken::new();
        let (sender, receiver) = oneshot::channel::<Option<Credentials>>();
        let pending = Mutex::new(HashMap::from([("request-1".to_owned(), sender)]));

        cancellation.cancel();
        let result = wait_for_credentials(receiver, &cancellation, Duration::from_secs(300)).await;
        remove_pending(&pending, "request-1");

        assert!(matches!(result, Err(CredentialWaitError::Cancelled)));
        assert!(pending.lock().is_ok_and(|requests| requests.is_empty()));
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CredentialWaitError {
    Cancelled,
}

async fn wait_for_credentials(
    receiver: oneshot::Receiver<Option<Credentials>>,
    cancellation: &CancellationToken,
    timeout: Duration,
) -> Result<Option<Credentials>, CredentialWaitError> {
    tokio::select! {
        _ = cancellation.cancelled() => Err(CredentialWaitError::Cancelled),
        result = tokio::time::timeout(timeout, receiver) => {
            Ok(result.ok().and_then(Result::ok).flatten())
        }
    }
}

fn remove_pending(
    pending: &Mutex<HashMap<String, oneshot::Sender<Option<Credentials>>>>,
    id: &str,
) -> bool {
    pending
        .lock()
        .ok()
        .is_some_and(|mut requests| requests.remove(id).is_some())
}

impl TauriCredentialBroker {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            pending: Mutex::new(HashMap::new()),
        }
    }

    pub fn answer(&self, id: &str, credentials: Option<Credentials>) -> bool {
        self.pending
            .lock()
            .ok()
            .and_then(|mut pending| pending.remove(id))
            .is_some_and(|sender| sender.send(credentials).is_ok())
    }
}

impl CredentialBroker for TauriCredentialBroker {
    fn request<'a>(
        &'a self,
        prompt: CredentialPrompt,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<Credentials>> {
        Box::pin(async move {
            if cancellation.is_cancelled() {
                return None;
            }
            let id = uuid::Uuid::new_v4().to_string();
            let (sender, receiver) = oneshot::channel();
            if let Ok(mut pending) = self.pending.lock() {
                pending.insert(id.clone(), sender);
            } else {
                return None;
            }
            let event = CredentialRequestEvent {
                id: &id,
                provider: &prompt.provider,
                share: &prompt.share,
                kind: match prompt.kind {
                    cfb_providers::CredentialKind::Password => "password",
                    cfb_providers::CredentialKind::Login => "login",
                },
            };
            if self.app.emit("credential-request", event).is_err() {
                remove_pending(&self.pending, &id);
                return None;
            }
            let result =
                wait_for_credentials(receiver, cancellation, Duration::from_secs(300)).await;
            let was_pending = remove_pending(&self.pending, &id);
            if matches!(result, Err(CredentialWaitError::Cancelled)) && was_pending {
                let event = CredentialRequestCancelledEvent { id: &id };
                let _ = self.app.emit("credential-request-cancelled", event);
            }
            result.ok().flatten()
        })
    }
}
