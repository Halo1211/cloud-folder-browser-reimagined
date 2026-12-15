use std::{sync::Arc, time::Duration};

use thiserror::Error;
use tokio::{sync::Mutex, time::sleep};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum BandwidthError {
    #[error("bandwidth limit is too large")]
    Overflow,
    #[error("bandwidth wait was cancelled")]
    Cancelled,
}

#[derive(Clone)]
pub struct BandwidthLimiter {
    bytes_per_second: u64,
    next_slot: Arc<Mutex<tokio::time::Instant>>,
}

/// Largest accepted KiB/s value (C# rejects above `long.MaxValue / 1024`).
const MAX_KIBIBYTES_PER_SECOND: u64 = (i64::MAX / 1024) as u64;

impl BandwidthLimiter {
    /// Creates a limiter. The C# constructor throws for values above
    /// `long.MaxValue / 1024` KiB/s; this infallible constructor saturates at
    /// that maximum instead of silently disabling the limit. Callers that
    /// need the rejection should use [`BandwidthLimiter::try_new`].
    pub fn new(kibibytes_per_second: i64) -> Self {
        let kibibytes = if kibibytes_per_second <= 0 {
            0
        } else {
            (kibibytes_per_second as u64).min(MAX_KIBIBYTES_PER_SECOND)
        };
        Self {
            bytes_per_second: kibibytes * 1024,
            next_slot: Arc::new(Mutex::new(tokio::time::Instant::now())),
        }
    }

    pub fn try_new(kibibytes_per_second: u64) -> Result<Self, BandwidthError> {
        if kibibytes_per_second > MAX_KIBIBYTES_PER_SECOND {
            return Err(BandwidthError::Overflow);
        }
        Ok(Self {
            bytes_per_second: kibibytes_per_second * 1024,
            next_slot: Arc::new(Mutex::new(tokio::time::Instant::now())),
        })
    }

    pub fn is_limited(&self) -> bool {
        self.bytes_per_second > 0
    }

    pub fn bytes_per_second(&self) -> u64 {
        self.bytes_per_second
    }

    pub async fn throttle(
        &self,
        bytes: usize,
        cancellation: Option<&CancellationToken>,
    ) -> Result<(), BandwidthError> {
        if cancellation.is_some_and(CancellationToken::is_cancelled) {
            return Err(BandwidthError::Cancelled);
        }
        if self.bytes_per_second == 0 || bytes == 0 {
            return Ok(());
        }
        let duration = Duration::try_from_secs_f64(bytes as f64 / self.bytes_per_second as f64)
            .unwrap_or(Duration::MAX);
        loop {
            let delay = {
                let mut next_slot = self.next_slot.lock().await;
                let now = tokio::time::Instant::now();
                if *next_slot <= now {
                    // A pathological byte count must not panic the overflow
                    // check; degenerate values simply stop throttling.
                    *next_slot = now.checked_add(duration).unwrap_or(now);
                    return Ok(());
                }
                *next_slot - now
            };
            if let Some(token) = cancellation {
                tokio::select! {
                    _ = token.cancelled() => return Err(BandwidthError::Cancelled),
                    _ = sleep(delay) => {}
                }
            } else {
                sleep(delay).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio_util::sync::CancellationToken;

    use super::*;

    #[tokio::test]
    async fn bandwidth_limiter_pre_cancelled_call_does_not_reserve_bandwidth() {
        let limiter = BandwidthLimiter::new(1);
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        let result = limiter.throttle(4096, Some(&cancellation)).await;
        assert!(matches!(result, Err(BandwidthError::Cancelled)));
        let follow_up =
            tokio::time::timeout(Duration::from_secs(1), limiter.throttle(1, None)).await;
        assert!(follow_up.is_ok_and(|result| result.is_ok()));
    }

    #[tokio::test(start_paused = true)]
    async fn bandwidth_limiter_cancelled_wait_does_not_delay_following_transfers() {
        let limiter = BandwidthLimiter::new(1);
        assert!(limiter.throttle(1024, None).await.is_ok());
        let cancellation = CancellationToken::new();
        let waiting = limiter.clone();
        let task_cancellation = cancellation.clone();
        let task =
            tokio::spawn(async move { waiting.throttle(4096, Some(&task_cancellation)).await });
        cancellation.cancel();
        let result = task.await;
        assert!(matches!(result, Ok(Err(BandwidthError::Cancelled))));
        let follow_up =
            tokio::time::timeout(Duration::from_secs(2), limiter.throttle(1, None)).await;
        assert!(follow_up.is_ok_and(|result| result.is_ok()));
    }

    #[tokio::test(start_paused = true)]
    async fn bandwidth_limiter_active_transfers_still_respect_aggregate_limit() {
        let limiter = BandwidthLimiter::new(1);
        let started = tokio::time::Instant::now();
        assert!(limiter.throttle(1024, None).await.is_ok());
        let first = limiter.clone();
        let second = limiter.clone();
        let (one, two) = tokio::join!(first.throttle(1024, None), second.throttle(1024, None));
        assert!(one.is_ok() && two.is_ok());
        assert!(started.elapsed() >= Duration::from_millis(1800));
    }

    #[test]
    fn bandwidth_limiter_overflow_cannot_silently_disable_limit() {
        assert!(matches!(
            BandwidthLimiter::try_new(i64::MAX as u64),
            Err(BandwidthError::Overflow)
        ));
        assert!(matches!(
            BandwidthLimiter::try_new((i64::MAX / 1024) as u64 + 1),
            Err(BandwidthError::Overflow)
        ));
        // The infallible constructor saturates at the maximum valid rate
        // instead of wrapping to unlimited.
        let limiter = BandwidthLimiter::new(i64::MAX);
        assert!(limiter.is_limited());
        assert_eq!(
            limiter.bytes_per_second(),
            ((i64::MAX / 1024) as u64) * 1024
        );
    }
}
