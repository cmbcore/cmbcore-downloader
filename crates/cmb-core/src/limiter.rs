use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Token-bucket rate limiter shared by all connections. Rate 0 = unlimited.
pub struct Limiter {
    bytes_per_sec: AtomicU64,
    state: Mutex<(f64, Instant)>,
}

impl Limiter {
    pub fn new(bytes_per_sec: u64) -> Self {
        Self { bytes_per_sec: AtomicU64::new(bytes_per_sec), state: Mutex::new((0.0, Instant::now())) }
    }

    pub fn set_rate(&self, bytes_per_sec: u64) {
        self.bytes_per_sec.store(bytes_per_sec, Ordering::Relaxed);
        *self.state.lock().unwrap() = (0.0, Instant::now());
    }

    pub fn rate(&self) -> u64 {
        self.bytes_per_sec.load(Ordering::Relaxed)
    }

    pub async fn acquire(&self, n: usize) {
        let rate = self.rate();
        if rate == 0 {
            return;
        }
        let wait = {
            let mut s = self.state.lock().unwrap();
            let now = Instant::now();
            let refill = now.duration_since(s.1).as_secs_f64() * rate as f64;
            // allow at most ~0.5 s of burst
            s.0 = (s.0 + refill).min(rate as f64 / 2.0);
            s.1 = now;
            s.0 -= n as f64;
            if s.0 < 0.0 { Duration::from_secs_f64(-s.0 / rate as f64) } else { Duration::ZERO }
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn limits_rate() {
        let l = Limiter::new(100_000);
        let start = Instant::now();
        for _ in 0..20 {
            l.acquire(10_000).await; // 200 KB at 100 KB/s
        }
        let el = start.elapsed().as_secs_f64();
        assert!(el > 1.3 && el < 2.6, "elapsed {el}");
    }
}
