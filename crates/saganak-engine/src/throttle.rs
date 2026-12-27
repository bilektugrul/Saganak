use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A token bucket shared by every connection it limits; one instance across downloads makes a global limit. A rate
/// of 0 means no limit, and the rate can change while downloads run.
pub struct Throttle {
    rate: AtomicU64,
    bucket: Mutex<Bucket>,
    /// First come, first served: whoever just had a turn goes to the back of the line.
    turn: tokio::sync::Mutex<()>,
}

/// The least one connection takes per turn; more at high speeds, so turns stay rare.
const TURN: u64 = 16 * 1024;

struct Bucket {
    available: f64,
    refilled_at: Instant,
}

impl Throttle {
    pub fn new(bytes_per_second: u64) -> Self {
        Self {
            rate: AtomicU64::new(bytes_per_second),
            bucket: Mutex::new(Bucket::empty()),
            turn: tokio::sync::Mutex::new(()),
        }
    }

    pub fn rate(&self) -> u64 {
        self.rate.load(Ordering::Relaxed)
    }

    pub fn set_rate(&self, bytes_per_second: u64) {
        self.rate.store(bytes_per_second, Ordering::Relaxed);
        *self.bucket.lock().unwrap_or_else(PoisonError::into_inner) = Bucket::empty();
    }

    /// Waits until `bytes` may pass; connections waiting at the same time take turns. At most one second's worth
    /// builds up while idle.
    pub async fn acquire(&self, bytes: usize) {
        let mut left = bytes;
        while left > 0 {
            let rate = self.rate();
            if rate == 0 {
                return;
            }
            let piece = left.min(usize::try_from(TURN.max(rate / 200)).unwrap_or(usize::MAX));
            let turn = self.turn.lock().await;
            self.take(piece).await;
            drop(turn);
            left -= piece;
        }
    }

    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    async fn take(&self, bytes: usize) {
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
    use std::sync::Arc;

    use super::*;

    #[tokio::test]
    async fn connections_reading_big_pieces_get_their_share_too() {
        let throttle = Arc::new(Throttle::new(1 << 20));
        let passed: Arc<Vec<AtomicU64>> = Arc::new((0..8).map(|_| AtomicU64::new(0)).collect());
        let tasks: Vec<_> = (0..8)
            .map(|i| {
                let (throttle, passed) = (Arc::clone(&throttle), Arc::clone(&passed));
                let piece = if i < 4 { 16 * 1024 } else { 256 * 1024 };
                tokio::spawn(async move {
                    loop {
                        throttle.acquire(piece).await;
                        passed[i].fetch_add(piece as u64, Ordering::Relaxed);
                    }
                })
            })
            .collect();
        tokio::time::sleep(Duration::from_secs(4)).await;
        for task in tasks {
            task.abort();
        }
        let passed: Vec<u64> = passed.iter().map(|p| p.load(Ordering::Relaxed)).collect();
        let total: u64 = passed.iter().sum();
        assert!(total <= 7 << 20, "{total}");
        assert!(passed[4..].iter().all(|p| p * 100 >= total * 3), "{passed:?}");
    }

    #[tokio::test]
    async fn a_piece_bigger_than_a_seconds_worth_still_passes() {
        let throttle = Throttle::new(8 * 1024);
        tokio::time::timeout(Duration::from_secs(10), throttle.acquire(16 * 1024))
            .await
            .unwrap();
    }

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
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
