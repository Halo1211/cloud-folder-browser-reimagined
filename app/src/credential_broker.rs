use std::{collections::HashMap, sync::Mutex, time::Duration};

use cfb_providers::{BoxFuture, CredentialBroker, CredentialPrompt, Credentials};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::events::{AppEvent, CredentialKindView, CredentialRequest, EventSink};

pub struct EguiCredentialBroker {
    sink: EventSink,
    pending: Mutex<HashMap<String, oneshot::Sender<Option<Credentials>>>>,
}

#[cfg(test)]
mod tests {
    use super::{CredentialWaitError, wait_for_credentials_and_cleanup};
    use cfb_providers::Credentials;
    use std::{collections::HashMap, sync::Mutex, time::Duration};
    use tokio::sync::oneshot;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn cancellation_interrupts_and_cleans_up_a_pending_credential_request() {
        let cancellation = CancellationToken::new();
        let (sender, receiver) = oneshot::channel::<Option<Credentials>>();
        let pending = Mutex::new(HashMap::from([("request-1".to_owned(), sender)]));

        let waiting = wait_for_credentials_and_cleanup(
            receiver,
            &cancellation,
            Duration::from_secs(300),
            &pending,
            "request-1",
        );
        tokio::pin!(waiting);
        tokio::select! {
            result = &mut waiting => panic!("credential request completed before cancellation: {result:?}"),
            _ = tokio::task::yield_now() => {}
        }

        cancellation.cancel();
        let (result, was_pending) = waiting.await;

        assert!(matches!(result, Err(CredentialWaitError::Cancelled)));
        assert!(was_pending);
        assert!(pending.lock().is_ok_and(|requests| requests.is_empty()));
    }

    #[tokio::test]
    async fn a_timeout_also_cleans_up_and_reports_itself() {
        let cancellation = CancellationToken::new();
        let (sender, receiver) = oneshot::channel::<Option<Credentials>>();
        let pending = Mutex::new(HashMap::from([("request-1".to_owned(), sender)]));

        let (result, was_pending) = wait_for_credentials_and_cleanup(
            receiver,
            &cancellation,
            Duration::from_millis(1),
            &pending,
            "request-1",
        )
        .await;

        assert!(matches!(result, Err(CredentialWaitError::TimedOut)));
        assert!(was_pending);
        assert!(pending.lock().is_ok_and(|requests| requests.is_empty()));
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CredentialWaitError {
    Cancelled,
    TimedOut,
}

/// Removes a pending prompt when the requesting future is dropped before the
/// wait completes (for example when a background task is aborted).
struct PendingRequestGuard<'a> {
    pending: &'a Mutex<HashMap<String, oneshot::Sender<Option<Credentials>>>>,
    id: String,
}

impl Drop for PendingRequestGuard<'_> {
    fn drop(&mut self) {
        remove_pending(self.pending, &self.id);
    }
}

async fn wait_for_credentials(
    receiver: oneshot::Receiver<Option<Credentials>>,
    cancellation: &CancellationToken,
    timeout: Duration,
) -> Result<Option<Credentials>, CredentialWaitError> {
    tokio::select! {
        _ = cancellation.cancelled() => Err(CredentialWaitError::Cancelled),
        result = tokio::time::timeout(timeout, receiver) => match result {
            Ok(Ok(credentials)) => Ok(credentials),
            Ok(Err(_)) => Ok(None),
            Err(_) => Err(CredentialWaitError::TimedOut),
        }
    }
}

async fn wait_for_credentials_and_cleanup(
    receiver: oneshot::Receiver<Option<Credentials>>,
    cancellation: &CancellationToken,
    timeout: Duration,
    pending: &Mutex<HashMap<String, oneshot::Sender<Option<Credentials>>>>,
    id: &str,
) -> (Result<Option<Credentials>, CredentialWaitError>, bool) {
    let result = wait_for_credentials(receiver, cancellation, timeout).await;
    let was_pending = remove_pending(pending, id);
    (result, was_pending)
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

impl EguiCredentialBroker {
    pub fn new(sink: EventSink) -> Self {
        Self {
            sink,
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

impl CredentialBroker for EguiCredentialBroker {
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
            let _pending_guard = PendingRequestGuard {
                pending: &self.pending,
                id: id.clone(),
            };
            let event = CredentialRequest {
                id: id.clone(),
                provider: prompt.provider.clone(),
                share: prompt.share.clone(),
                kind: match prompt.kind {
                    cfb_providers::CredentialKind::Password => CredentialKindView::Password,
                    cfb_providers::CredentialKind::Login => CredentialKindView::Login,
                },
            };
            self.sink.send(AppEvent::CredentialRequest(event));
            let (result, was_pending) = wait_for_credentials_and_cleanup(
                receiver,
                cancellation,
                Duration::from_secs(300),
                &self.pending,
                &id,
            )
            .await;
            if result.is_err() && was_pending {
                self.sink
                    .send(AppEvent::CredentialRequestCancelled { id: id.clone() });
            }
            result.ok().flatten()
        })
    }
}
