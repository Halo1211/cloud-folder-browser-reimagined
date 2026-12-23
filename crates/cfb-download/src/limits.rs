use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};

use cfb_net::BandwidthLimiter;
use tokio::{
    select,
    sync::{OwnedSemaphorePermit, Semaphore, watch},
};
use tokio_util::sync::CancellationToken;

const MAX_TRACKED_HOSTS: usize = 256;

/// Limits shared by every download manager in an application instance.
pub struct GlobalLimits {
    concurrent: Arc<Semaphore>,
    per_host: usize,
    hosts: Arc<Mutex<HashMap<String, Weak<Semaphore>>>>,
    overflow_host: Arc<Semaphore>,
    bandwidth: BandwidthLimiter,
}

impl GlobalLimits {
    pub fn new(
        max_concurrent: usize,
        max_concurrent_per_host: usize,
        bandwidth_limit_kib_per_second: u64,
    ) -> Self {
        Self {
            concurrent: Arc::new(Semaphore::new(max_concurrent.clamp(1, 64))),
            per_host: max_concurrent_per_host.clamp(1, 32),
            hosts: Arc::new(Mutex::new(HashMap::new())),
            overflow_host: Arc::new(Semaphore::new(max_concurrent_per_host.clamp(1, 32))),
            bandwidth: BandwidthLimiter::new(
                i64::try_from(bandwidth_limit_kib_per_second).unwrap_or(i64::MAX),
            ),
        }
    }

    pub fn bandwidth_limiter(&self) -> BandwidthLimiter {
        self.bandwidth.clone()
    }

    pub(crate) async fn acquire(
        &self,
        host: &str,
        cancellation: &CancellationToken,
        paused: &mut watch::Receiver<bool>,
    ) -> Result<Option<GlobalLimitPermit>, tokio::sync::AcquireError> {
        // Take the contended per-host permit first: holding a global slot
        // while waiting for a busy host would starve jobs for other hosts.
        let (host_semaphore, tracked) = self.host_semaphore(host);
        let per_host = select! {
            permit = Arc::clone(&host_semaphore).acquire_owned() => permit?,
            _ = cancellation.cancelled() => return Ok(None),
            changed = paused.changed() => {
                if changed.is_err() || *paused.borrow() { return Ok(None); }
                return Ok(None);
            }
        };
        let concurrent = select! {
            permit = Arc::clone(&self.concurrent).acquire_owned() => permit?,
            _ = cancellation.cancelled() => return Ok(None),
            changed = paused.changed() => {
                if changed.is_err() || *paused.borrow() { return Ok(None); }
                return Ok(None);
            }
        };
        Ok(Some(GlobalLimitPermit {
            _concurrent: concurrent,
            _host: HostPermit {
                permit: Some(per_host),
                semaphore: host_semaphore,
                map: Arc::downgrade(&self.hosts),
                key: tracked.then(|| host.to_owned()),
            },
        }))
    }

    fn host_semaphore(&self, host: &str) -> (Arc<Semaphore>, bool) {
        let Ok(mut hosts) = self.hosts.lock() else {
            return (Arc::clone(&self.overflow_host), false);
        };
        hosts.retain(|_, semaphore| semaphore.strong_count() > 0);
        if let Some(semaphore) = hosts.get(host).and_then(Weak::upgrade) {
            return (semaphore, true);
        }
        if hosts.len() >= MAX_TRACKED_HOSTS {
            return (Arc::clone(&self.overflow_host), false);
        }
        let semaphore = Arc::new(Semaphore::new(self.per_host));
        hosts.insert(host.to_owned(), Arc::downgrade(&semaphore));
        (semaphore, true)
    }
}

pub(crate) struct GlobalLimitPermit {
    _concurrent: OwnedSemaphorePermit,
    _host: HostPermit,
}

struct HostPermit {
    permit: Option<OwnedSemaphorePermit>,
    semaphore: Arc<Semaphore>,
    map: Weak<Mutex<HashMap<String, Weak<Semaphore>>>>,
    key: Option<String>,
}

impl Drop for HostPermit {
    fn drop(&mut self) {
        self.permit.take();
        let (Some(map), Some(key)) = (self.map.upgrade(), self.key.as_ref()) else {
            return;
        };
        let Ok(mut hosts) = map.lock() else {
            return;
        };
        // Check under the lock: a concurrent acquirer can upgrade the Weak
        // between a lock-free strong-count check and the removal.
        let Some(existing) = hosts.get(key).and_then(Weak::upgrade) else {
            return;
        };
        // `existing` plus `self.semaphore` are the only strong references
        // when nobody else holds or is acquiring this host.
        if Arc::ptr_eq(&existing, &self.semaphore) && Arc::strong_count(&existing) == 2 {
            hosts.remove(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::{sync::watch, time::Duration};
    use tokio_util::sync::CancellationToken;

    use super::*;

    #[tokio::test]
    async fn idle_host_semaphore_entry_is_removed_after_permit_drop() {
        let limits = GlobalLimits::new(2, 1, 0);
        let cancellation = CancellationToken::new();
        let (_paused_sender, mut paused) = watch::channel(false);

        let permit = limits
            .acquire("example.test:443", &cancellation, &mut paused)
            .await
            .ok()
            .flatten();
        assert!(permit.is_some());
        assert_eq!(limits.hosts.lock().map(|hosts| hosts.len()).ok(), Some(1));

        drop(permit);

        assert_eq!(limits.hosts.lock().map(|hosts| hosts.len()).ok(), Some(0));
    }

    #[tokio::test]
    async fn host_semaphore_survives_a_concurrent_acquire_during_drop() {
        let limits = Arc::new(GlobalLimits::new(2, 1, 0));
        let cancellation = CancellationToken::new();
        let (_paused_sender, mut paused) = watch::channel(false);
        let permit = limits
            .acquire("race.test:443", &cancellation, &mut paused)
            .await
            .ok()
            .flatten();
        assert!(permit.is_some());

        // Hold the map lock: the dropping permit blocks after its old
        // lock-free strong-count check, and we upgrade the Weak meanwhile.
        let guard = limits
            .hosts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let handle = std::thread::spawn(move || drop(permit));
        std::thread::sleep(Duration::from_millis(100));
        let upgraded = guard
            .get("race.test:443")
            .and_then(std::sync::Weak::upgrade);
        assert!(upgraded.is_some());
        drop(guard);
        handle
            .join()
            .unwrap_or_else(|_| panic!("permit drop thread should finish"));

        assert!(
            limits
                .hosts
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .contains_key("race.test:443")
        );
        drop(upgraded);
    }

    #[tokio::test]
    async fn host_waiter_does_not_starve_other_hosts() {
        let limits = Arc::new(GlobalLimits::new(2, 1, 0));
        let cancellation = CancellationToken::new();
        let (_paused_sender, mut paused) = watch::channel(false);
        let held = limits
            .acquire("busy.test:443", &cancellation, &mut paused)
            .await
            .ok()
            .flatten();
        assert!(held.is_some());

        let waiter_limits = Arc::clone(&limits);
        let waiter = tokio::spawn(async move {
            let (_sender, mut paused) = watch::channel(false);
            waiter_limits
                .acquire("busy.test:443", &CancellationToken::new(), &mut paused)
                .await
        });
        tokio::time::sleep(Duration::from_millis(10)).await;

        // The busy host's waiter must not hold the only global permit while
        // it waits, otherwise this acquire times out.
        let (_free_sender, mut free_paused) = watch::channel(false);
        let available = tokio::time::timeout(
            Duration::from_millis(100),
            limits.acquire("free.test:443", &CancellationToken::new(), &mut free_paused),
        )
        .await;
        assert!(available.is_ok_and(|result| result.is_ok_and(|permit| permit.is_some())));

        drop(held);
        assert!(matches!(waiter.await, Ok(Ok(Some(_)))));
    }

    #[tokio::test]
    async fn cancelled_waiter_does_not_retain_global_concurrency_permit() {
        let limits = Arc::new(GlobalLimits::new(1, 1, 0));
        let cancellation = CancellationToken::new();
        let (_paused_sender, mut paused) = watch::channel(false);
        let held = limits
            .acquire("first.test:443", &cancellation, &mut paused)
            .await
            .ok()
            .flatten();
        let waiter_limits = limits.clone();
        let waiter_cancellation = CancellationToken::new();
        let cancel_waiter = waiter_cancellation.clone();
        let (paused_sender, mut waiter_paused) = watch::channel(false);
        let waiter = tokio::spawn(async move {
            waiter_limits
                .acquire("second.test:443", &waiter_cancellation, &mut waiter_paused)
                .await
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        cancel_waiter.cancel();
        assert!(matches!(waiter.await, Ok(Ok(None))));
        drop(paused_sender);
        drop(held);

        let (_resumed_sender, mut resumed) = watch::channel(false);
        let available = tokio::time::timeout(
            Duration::from_millis(100),
            limits.acquire("third.test:443", &CancellationToken::new(), &mut resumed),
        )
        .await;
        assert!(available.is_ok_and(|result| result.is_ok_and(|permit| permit.is_some())));
    }
}
