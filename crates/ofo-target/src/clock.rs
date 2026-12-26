//! Sleep-counting monotonic clock utilities and security TTL constants.

use std::sync::atomic::{AtomicU64, Ordering};

/// `file_ref` TTL: 5 minutes (300,000 ms) measured on a sleep-counting clock.
pub const FILE_REF_TTL_MS: u64 = 300_000;

/// `ConfirmationRequest` challenge TTL: 60 seconds (60,000 ms) measured on a sleep-counting clock.
pub const CONFIRMATION_TTL_MS: u64 = 60_000;

/// `freshness_token` TTL: 30 seconds (30,000 ms) measured on a sleep-counting clock.
pub const FRESHNESS_TOKEN_TTL_MS: u64 = 30_000;

/// Maximum concurrent pending `ConfirmationRequest`s allowed per Controller.
pub const MAX_PENDING_CONFIRMATIONS_PER_CONTROLLER: usize = 3;

/// Returns milliseconds from an OS sleep-counting monotonic clock (`CLOCK_BOOTTIME` on Linux).
///
/// Never pauses across system suspend, preventing expired security TTLs from surviving sleep.
pub fn boottime_now_ms() -> u64 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let ts = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
        let secs_ms = u64::try_from(ts.tv_sec).unwrap_or(0).saturating_mul(1_000);
        let nanos_ms = u64::try_from(ts.tv_nsec).unwrap_or(0) / 1_000_000;
        secs_ms.saturating_add(nanos_ms)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        use std::sync::OnceLock;
        use std::time::Instant;

        static START: OnceLock<Instant> = OnceLock::new();
        let start = START.get_or_init(Instant::now);
        u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// Abstract monotonic clock for security TTL enforcement.
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> u64;
}

/// Production clock backed by [`boottime_now_ms`].
#[derive(Debug, Clone, Copy, Default)]
pub struct BoottimeClock;

impl Clock for BoottimeClock {
    fn now_ms(&self) -> u64 {
        boottime_now_ms()
    }
}

/// Deterministic controllable clock for testing TTL expiration without wall-clock sleeps.
#[derive(Debug)]
pub struct ManualClock {
    now: AtomicU64,
}

impl ManualClock {
    pub fn new(initial_ms: u64) -> Self {
        Self {
            now: AtomicU64::new(initial_ms),
        }
    }

    pub fn advance(&self, delta_ms: u64) -> u64 {
        self.now.fetch_add(delta_ms, Ordering::SeqCst) + delta_ms
    }

    pub fn set(&self, ms: u64) {
        self.now.store(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boottime_clock_is_monotonic_and_nonzero() {
        let t1 = boottime_now_ms();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let t2 = boottime_now_ms();
        assert!(t2 >= t1);
        assert!(t2 - t1 >= 4);
    }
}
