use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A token bucket shared by every connection it limits; one instance across downloads makes a global limit. A rate
/// of 0 means no limit, and the rate can change while downloads run.
pub struct Throttle {
    rate: AtomicU64,
    bucket: Mutex<Bucket>,
}

struct Bucket {
    available: f64,
    refilled_at: Instant,
}

impl Throttle {
    pub fn new(bytes_per_second: u64) -> Self {
        Self {
            rate: AtomicU64::new(bytes_per_second),
            bucket: Mutex::new(Bucket::empty()),
        }
    }

    pub fn rate(&self) -> u64 {
        self.rate.load(Ordering::Relaxed)
    }

    pub fn set_rate(&self, bytes_per_second: u64) {
        self.rate.store(bytes_per_second, Ordering::Relaxed);
        *self.bucket.lock().unwrap_or_else(PoisonError::into_inner) = Bucket::empty();
    }

    /// Waits until `bytes` may pass. At most one second's worth builds up while idle.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    pub async fn acquire(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let wanted = bytes as f64;
        loop {
            let rate = self.rate();
            if rate == 0 {
                return;
            }
            let rate_f = rate as f64;
            let wait = {
                let mut bucket = self.bucket.lock().unwrap_or_else(PoisonError::into_inner);
                let now = Instant::now();
                let elapsed = now.duration_since(bucket.refilled_at).as_secs_f64();
                bucket.refilled_at = now;
                bucket.available = (bucket.available + elapsed * rate_f).min(rate_f);
                if bucket.available >= wanted || (bucket.available >= rate_f && wanted > rate_f) {
                    bucket.available -= wanted;
                    None
                } else {
                    Some(Duration::from_secs_f64((wanted - bucket.available) / rate_f))
                }
            };
            match wait {
                None => return,
                Some(wait) => {
                    tokio::time::sleep(wait.clamp(Duration::from_millis(1), Duration::from_secs(1))).await;
                }
            }
        }
    }
}

impl Bucket {
    fn empty() -> Self {
        Self {
            available: 0.0,
            refilled_at: Instant::now(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn limits_and_unlimits() {
        let throttle = Throttle::new(100 * 1024);
        let started = Instant::now();
        for _ in 0..5 {
            throttle.acquire(10 * 1024).await;
        }
        assert!(
            started.elapsed() >= Duration::from_millis(400),
            "{:?}",
            started.elapsed()
        );
        throttle.set_rate(0);
        let started = Instant::now();
        throttle.acquire(1 << 30).await;
        assert!(started.elapsed() < Duration::from_millis(50));
    }
}
