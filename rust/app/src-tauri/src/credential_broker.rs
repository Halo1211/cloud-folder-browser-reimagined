use std::{collections::HashMap, sync::Mutex, time::Duration};

use cfb_providers::{BoxFuture, CredentialBroker, CredentialPrompt, Credentials};
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CredentialRequestEvent<'a> {
    id: &'a str,
    provider: &'a str,
    share: &'a str,
    kind: &'static str,
}

pub struct TauriCredentialBroker {
    app: AppHandle,
    pending: Mutex<HashMap<String, oneshot::Sender<Option<Credentials>>>>,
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
    fn request<'a>(&'a self, prompt: CredentialPrompt) -> BoxFuture<'a, Option<Credentials>> {
        Box::pin(async move {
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
                if let Ok(mut pending) = self.pending.lock() {
                    pending.remove(&id);
                }
                return None;
            }
            let result = tokio::time::timeout(Duration::from_secs(300), receiver)
                .await
                .ok()
                .and_then(Result::ok)
                .flatten();
            if let Ok(mut pending) = self.pending.lock() {
                pending.remove(&id);
            }
            result
        })
    }
}
